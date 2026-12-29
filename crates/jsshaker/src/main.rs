use std::{
  fs::{self, File},
  io::Write,
  path::PathBuf,
};

use clap::Parser;
use flate2::{Compression, write::GzEncoder};
use jsshaker::{
  JsShakerOptions, TreeShakeConfig, TreeShakeJsxPreset, tree_shake,
  vfs::{SingleFileFs, StdFs, Vfs, normalize_path::normalize},
};
use oxc::{
  codegen::{CodegenOptions, CommentOptions},
  minifier::{MangleOptions, MinifierOptions},
};

#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
  path: String,

  #[arg(short, long, default_value_t = false)]
  single_file: bool,

  /// Output file in single-file mode, or an empty output directory in multi-file mode.
  #[arg(short, long)]
  output: Option<String>,

  #[arg(short, long, default_value_t = false)]
  no_shake: bool,

  #[arg(short, long, default_value_t = false)]
  minify: bool,

  #[arg(short, long, default_value_t = String::from("recommended"))]
  preset: String,

  #[arg(short, long, default_value_t = true)]
  jsx: bool,

  #[arg(short, long, default_value_t = false)]
  advanced: bool,

  #[arg(long, default_value_t = String::from("on"))]
  // on/off/all
  folding: String,

  #[arg(long, default_value_t = String::from("on"))]
  // on/off/only
  mangle: String,

  #[arg(short, long, default_value_t = 2)]
  recursion_depth: usize,

  #[arg(long, default_value_t = false)]
  no_remember_exhausted: bool,

  #[arg(long, default_value_t = false)]
  no_fn_cache: bool,

  #[arg(long, default_value_t = false)]
  fn_stats: bool,
}

fn main() {
  let args = Args::parse();

  let jsx = if args.jsx { TreeShakeJsxPreset::React } else { TreeShakeJsxPreset::None };
  let shake_disabled = TreeShakeConfig { jsx, ..TreeShakeConfig::disabled() };
  let shake_enabled = TreeShakeConfig {
    jsx,
    advanced: args.advanced,
    folding: match args.folding.as_str() {
      "on" => true,
      "off" => false,
      "all" => true,
      _ => {
        eprintln!("Invalid --folding: {}", args.folding);
        std::process::exit(1);
      }
    },
    max_folding_string_length: if args.folding == "all" {
      usize::MAX
    } else {
      TreeShakeConfig::recommended().max_folding_string_length
    },
    mangling: match args.mangle.as_str() {
      "on" => Some(false),
      "off" => None,
      "only" => Some(true),
      _ => {
        eprintln!("Invalid --mangle: {}", args.mangle);
        std::process::exit(1);
      }
    },
    max_recursion_depth: args.recursion_depth,
    remember_exhausted_variables: !args.no_remember_exhausted,
    enable_fn_cache: !args.no_fn_cache,
    enable_fn_stats: args.fn_stats,
    ..match args.preset.as_str() {
      "safest" => TreeShakeConfig::safest(),
      "recommended" => TreeShakeConfig::recommended(),
      "smallest" => TreeShakeConfig::smallest(),
      _ => {
        eprintln!("Invalid preset: {}", args.preset);
        std::process::exit(1);
      }
    }
  };

  let minify_options = MinifierOptions {
    mangle: Some(MangleOptions { top_level: true, ..Default::default() }),
    ..Default::default()
  };
  let min_codegen_options =
    CodegenOptions { minify: true, comments: CommentOptions::disabled(), ..Default::default() };

  if args.single_file {
    let source = match std::fs::read_to_string(&args.path) {
      Err(why) => {
        eprintln!("Couldn't read {}: {}", args.path, why);
        std::process::exit(1);
      }
      Ok(content) => content,
    };

    let start_time = std::time::Instant::now();

    let copied = tree_shake(
      JsShakerOptions {
        vfs: SingleFileFs(source.clone()),
        config: shake_disabled.clone(),
        minify_options: None,
        codegen_options: CodegenOptions::default(),
        source_map: false,
      },
      SingleFileFs::ENTRY_PATH.to_string(),
    );
    let copied_code = copied.codegen_return[SingleFileFs::ENTRY_PATH].code.clone();
    let minified = tree_shake(
      JsShakerOptions {
        vfs: SingleFileFs(source.clone()),
        config: shake_disabled.clone(),
        minify_options: Some(minify_options.clone()),
        codegen_options: min_codegen_options.clone(),
        source_map: false,
      },
      SingleFileFs::ENTRY_PATH.to_string(),
    );
    let minified_code = minified.codegen_return[SingleFileFs::ENTRY_PATH].code.clone();
    let shaken = tree_shake(
      JsShakerOptions {
        vfs: SingleFileFs(source.clone()),
        config: shake_enabled,
        minify_options: None,
        codegen_options: CodegenOptions::default(),
        source_map: false,
      },
      SingleFileFs::ENTRY_PATH.to_string(),
    );
    let shaken_code = shaken.codegen_return[SingleFileFs::ENTRY_PATH].code.clone();
    let shaken_minified = tree_shake(
      JsShakerOptions {
        vfs: SingleFileFs(shaken_code.clone()),
        config: shake_disabled.clone(),
        minify_options: Some(minify_options.clone()),
        codegen_options: min_codegen_options,
        source_map: false,
      },
      SingleFileFs::ENTRY_PATH.to_string(),
    );
    let shaken_minified_code =
      shaken_minified.codegen_return[SingleFileFs::ENTRY_PATH].code.clone();

    let elapsed = start_time.elapsed();

    for diagnostic in shaken.diagnostics.iter() {
      eprintln!("{}", diagnostic);
    }

    eprintln!("Completed in {:?}", elapsed);
    eprintln!("Original: {}B", copied_code.len());
    eprintln!("Minified: {}B", minified_code.len());
    eprintln!("  Shaken: {}B", shaken_code.len());
    eprintln!("    Both: {}B", shaken_minified_code.len());
    eprintln!(
      "Minified/Both = {:.2}%",
      (shaken_minified_code.len() as f64 / minified_code.len() as f64) * 100.0
    );

    let explicit_output = args.output.is_some();
    // If the input file is dir/a.js, the output file will be dir/a.out.js
    let output_path = args.output.map_or_else(
      || {
        let mut output_path = PathBuf::from(&args.path);
        if !args.no_shake {
          output_path.set_extension("out.js");
        }
        if args.minify {
          output_path.set_extension("min.js");
        }
        if args.no_shake && !args.minify {
          output_path.set_extension("copy.js");
        }
        output_path
      },
      |output| {
        if output == "." { (&args.path).into() } else { output.into() }
      },
    );

    let output_file =
      if explicit_output { File::create(&output_path) } else { File::create_new(&output_path) };
    let mut output_file = match output_file {
      Err(why) => {
        eprintln!("Couldn't create {}: {}", output_path.display(), why);
        std::process::exit(1);
      }
      Ok(file) => file,
    };

    let code = match (!args.no_shake, args.minify) {
      (true, true) => shaken_minified_code,
      (true, false) => shaken_code,
      (false, true) => minified_code,
      (false, false) => copied_code,
    };
    match output_file.write_all(code.as_bytes()) {
      Err(why) => {
        eprintln!("Couldn't write to {}: {}", output_path.display(), why);
        std::process::exit(1);
      }
      Ok(_) => {
        println!("Wrote to {}", output_path.display());
      }
    }
  } else {
    let start_time = std::time::Instant::now();

    let shaken = tree_shake(
      JsShakerOptions {
        vfs: StdFs,
        config: shake_enabled,
        minify_options: args.minify.then_some(minify_options.clone()),
        codegen_options: if args.minify {
          min_codegen_options.clone()
        } else {
          CodegenOptions::default()
        },
        source_map: false,
      },
      args.path.clone(),
    );

    for diagnostic in shaken.diagnostics.iter() {
      eprintln!("{}", diagnostic);
    }

    let cwd = std::env::current_dir().unwrap_or_else(|error| {
      eprintln!("Couldn't read the working directory: {error}");
      std::process::exit(1);
    });
    let out_dir: PathBuf =
      PathBuf::from(args.output.unwrap_or_else(|| "output".into())).components().collect();
    let outputs = shaken
      .codegen_return
      .into_iter()
      .map(|(path, codegen_return)| {
        let absolute_path = normalize(&cwd.join(&path));
        let relative_path = absolute_path
          .strip_prefix(&cwd)
          .ok()
          .filter(|path| !path.as_os_str().is_empty())
          .unwrap_or_else(|| {
            eprintln!("Module path {path} must be inside the working directory");
            std::process::exit(1);
          });
        (path, out_dir.join(relative_path), codegen_return)
      })
      .collect::<Vec<_>>();

    let prepare_out_dir = || {
      fs::create_dir_all(&out_dir)?;
      if !fs::symlink_metadata(&out_dir)?.is_dir() || fs::read_dir(&out_dir)?.next().is_some() {
        return Err(std::io::Error::other("expected an empty directory"));
      }
      Ok(())
    };
    if let Err(error) = prepare_out_dir() {
      eprintln!("Couldn't use output directory {}: {error}", out_dir.display());
      std::process::exit(1);
    }

    let mut input_total = 0;
    let mut output_total = 0;
    let mut input_g_total = 0;
    let mut output_g_total = 0;
    for (path, out_path, codegen_return) in outputs {
      let orig_ext = if let Some(ext) = out_path.extension() {
        format!("orig.{}", ext.to_string_lossy())
      } else {
        "orig".to_string()
      };
      let copy_path = out_path.with_extension(orig_ext);
      println!("{}\t--> {}", path, out_path.display());

      if let Err(e) = fs::create_dir_all(out_path.parent().unwrap()) {
        eprintln!("Couldn't create directory {}: {}", out_dir.display(), e);
        std::process::exit(1);
      }
      let mut output_file = match File::create_new(&out_path) {
        Err(why) => {
          eprintln!("Couldn't create {}: {}", out_path.display(), why);
          std::process::exit(1);
        }
        Ok(file) => file,
      };
      output_file.write_all(codegen_return.code.as_bytes()).unwrap();

      let source = StdFs.read_file(&path);

      let non_shaken = tree_shake(
        JsShakerOptions {
          vfs: SingleFileFs(source.clone()),
          config: shake_disabled.clone(),
          minify_options: args.minify.then_some(minify_options.clone()),
          codegen_options: if args.minify {
            min_codegen_options.clone()
          } else {
            CodegenOptions::default()
          },
          source_map: false,
        },
        SingleFileFs::ENTRY_PATH.to_string(),
      );
      let non_shaken_code = non_shaken.codegen_return[SingleFileFs::ENTRY_PATH].code.clone();

      let mut copy_file = match File::create_new(&copy_path) {
        Err(why) => {
          eprintln!("Couldn't create {}: {}", copy_path.display(), why);
          std::process::exit(1);
        }
        Ok(file) => file,
      };
      copy_file.write_all(non_shaken_code.as_bytes()).unwrap();

      input_total += non_shaken_code.len();
      output_total += codegen_return.code.len();
      println!(
        "    [RAW]  Original: {}B\t{}: {}B\t{}: {}B\tRate: {:.2}%",
        source.len(),
        if args.minify { "Shaken&Minified" } else { "Shaken" },
        codegen_return.code.len(),
        if args.minify { "Minified" } else { "Copied" },
        non_shaken_code.len(),
        (codegen_return.code.len() as f64 / non_shaken_code.len() as f64) * 100.0
      );

      let source_g_size = get_gzipped_size(&source);
      let input_g_size = get_gzipped_size(&non_shaken_code);
      let output_g_size = get_gzipped_size(&codegen_return.code);
      input_g_total += input_g_size;
      output_g_total += output_g_size;
      println!(
        "    [GZIP] Original: {}B\t{}: {}B\t{}: {}B\tRate: {:.2}%",
        source_g_size,
        if args.minify { "Shaken&Minified" } else { "Shaken" },
        output_g_size,
        if args.minify { "Minified" } else { "Copied" },
        input_g_size,
        (output_g_size as f64 / input_g_size as f64) * 100.0,
      );
    }

    let elapsed = start_time.elapsed();
    println!("-------------------");
    println!(
      "Completed in {:?}\tRate: {:.2}%\tGzipped Rate: {:.2}%",
      elapsed,
      (output_total as f64 / input_total as f64) * 100.0,
      (output_g_total as f64 / input_g_total as f64) * 100.0,
    );
  }
}

fn get_gzipped_size(content: &str) -> usize {
  let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
  encoder.write_all(content.as_bytes()).unwrap();
  encoder.finish().unwrap().len()
}
