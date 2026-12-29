use std::{
  fs::{self, File},
  io::Write,
  path::{Path, PathBuf},
};

use clap::Parser;
use jsshaker::{
  JsShakerOptions, JsShakerReturn, TreeShakeConfig, TreeShakeJsxPreset, tree_shake,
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

  let minify_options = args.minify.then(|| MinifierOptions {
    mangle: Some(MangleOptions { top_level: true, ..Default::default() }),
    // A second DCE pass can erase observable reads before initialization.
    compress: None,
  });
  let codegen_options = if args.minify {
    CodegenOptions { minify: true, comments: CommentOptions::disabled(), ..Default::default() }
  } else {
    CodegenOptions::default()
  };
  let start_time = std::time::Instant::now();

  if args.single_file {
    let source = fs::read_to_string(&args.path).unwrap_or_else(|error| {
      eprintln!("Couldn't read {}: {error}", args.path);
      std::process::exit(1);
    });
    let code = single_output(tree_shake(
      JsShakerOptions {
        vfs: SingleFileFs(source),
        config: if args.no_shake { shake_disabled } else { shake_enabled },
        minify_options,
        codegen_options,
        source_map: false,
      },
      SingleFileFs::ENTRY_PATH.to_string(),
    ));

    let input_path = PathBuf::from(&args.path);
    let output_path = match args.output.as_deref() {
      Some(".") => input_path,
      Some(output) => PathBuf::from(output),
      None => input_path.with_extension(match (args.minify, args.no_shake) {
        (true, _) => "min.js",
        (false, true) => "copy.js",
        (false, false) => "out.js",
      }),
    };
    write_output(&output_path, &code, args.output.is_some());
    println!("Wrote to {}", output_path.display());
  } else {
    let shaken = tree_shake(
      JsShakerOptions {
        vfs: StdFs,
        config: shake_enabled,
        minify_options: minify_options.clone(),
        codegen_options: codegen_options.clone(),
        source_map: false,
      },
      args.path,
    );
    report_diagnostics(&shaken);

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
        let original = single_output(tree_shake(
          JsShakerOptions {
            vfs: SingleFileFs(StdFs.read_file(&path).unwrap_or_else(|err| {
              eprintln!("{path}: {err}");
              std::process::exit(1)
            })),
            config: shake_disabled.clone(),
            minify_options: minify_options.clone(),
            codegen_options: codegen_options.clone(),
            source_map: false,
          },
          SingleFileFs::ENTRY_PATH.to_string(),
        ));
        (path, out_dir.join(relative_path), codegen_return.code, original)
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

    for (path, out_path, code, original) in outputs {
      let orig_ext = out_path
        .extension()
        .map_or_else(|| "orig".to_string(), |ext| format!("orig.{}", ext.to_string_lossy()));
      let copy_path = out_path.with_extension(orig_ext);
      let parent = out_path.parent().unwrap_or(&out_dir);
      if let Err(error) = fs::create_dir_all(parent) {
        eprintln!("Couldn't create directory {}: {error}", parent.display());
        std::process::exit(1);
      }
      write_output(&out_path, &code, false);
      write_output(&copy_path, &original, false);
      println!("{path}\t--> {}", out_path.display());
    }
  }
  eprintln!("Completed in {:?}", start_time.elapsed());
}

fn report_diagnostics(result: &JsShakerReturn) {
  for diagnostic in &result.diagnostics {
    eprintln!("{diagnostic}");
  }
  if result.codegen_return.is_empty() {
    eprintln!("No output generated");
    std::process::exit(1);
  }
}

fn single_output(mut result: JsShakerReturn) -> String {
  report_diagnostics(&result);
  match result.codegen_return.remove(SingleFileFs::ENTRY_PATH) {
    Some(output) => output.code,
    None => {
      eprintln!("No output generated for the entry module");
      std::process::exit(1);
    }
  }
}

fn write_output(path: &Path, code: &str, overwrite: bool) {
  let result = if overwrite {
    fs::write(path, code)
  } else {
    File::create_new(path).and_then(|mut file| file.write_all(code.as_bytes()))
  };
  if let Err(error) = result {
    eprintln!("Couldn't write to {}: {error}", path.display());
    std::process::exit(1);
  }
}
