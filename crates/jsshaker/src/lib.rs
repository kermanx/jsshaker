mod analyzer;
mod builtins;
mod config;
mod dep;
mod entity;
mod folding;
mod mangling;
mod module;
mod nodes;
mod scope;
mod transformer;
mod utils;
mod value;
pub mod vfs;

use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

pub use analyzer::Analyzer;
pub use config::{TreeShakeConfig, TreeShakeJsxPreset};
use mangling::ManglerTransformer;
pub use mangling::ManglingStats;
use module::ModuleInfo;
pub use oxc;
use oxc::{
  allocator::Allocator,
  codegen::{Codegen, CodegenOptions, CodegenReturn},
  minifier::{Minifier, MinifierOptions},
};
use rustc_hash::FxHashMap;
use transformer::Transformer;
use utils::ast;
pub use value::FnStats;
use vfs::Vfs;

use crate::vfs::normalize_path;

pub struct JsShakerOptions<F: Vfs> {
  pub vfs: F,
  pub config: TreeShakeConfig,
  pub minify_options: Option<MinifierOptions>,
  pub codegen_options: CodegenOptions,
  pub source_map: bool,
}

#[derive(Default)]
pub struct JsShakerReturn {
  /// Empty on failure. In that case diagnostics contains the cause.
  pub codegen_return: FxHashMap<String, CodegenReturn>,
  pub diagnostics: BTreeSet<String>,
  pub fn_stats: Option<FnStats>,
  pub mangling_stats: Option<mangling::ManglingStats>,
}

pub fn tree_shake<F: Vfs + 'static>(options: JsShakerOptions<F>, entry: String) -> JsShakerReturn {
  let JsShakerOptions { vfs, config, minify_options, codegen_options, source_map } = options;

  if config.enabled {
    let allocator = Allocator::default();
    let config = allocator.alloc(config);
    config.normalize();

    // Step 1: Analyze
    let Analyzer {
      modules,
      diagnostics,
      folder,
      mut mangler,
      data,
      included_atoms,
      conditional_data,
      fn_stats,
      ..
    } = {
      let mut analyzer = Analyzer::new_in(Box::new(vfs), config, &allocator);
      if let Some(module_id) = analyzer.parse_module(normalize_path::normalize_str(&entry)) {
        analyzer.exec_module(module_id);
        analyzer.post_analysis();
      }
      if analyzer.analysis_aborted() {
        return JsShakerReturn { diagnostics: analyzer.diagnostics, ..Default::default() };
      }
      analyzer
    };
    let mangler = Rc::new(RefCell::new(&mut mangler));
    let mut codegen_return = FxHashMap::default();
    let mangling_stats = config.enable_mangling_stats.then(Default::default);
    for module_info in modules.modules {
      let ModuleInfo { path, program, semantic, .. } = module_info;

      // Step 2: Transform
      let transformer = Transformer::new(
        config,
        &allocator,
        path,
        &data,
        &included_atoms,
        &conditional_data,
        &folder,
        mangler.clone(),
        semantic,
        mangling_stats.clone(),
      );
      let mut program = if config.mangling == Some(true) {
        ManglerTransformer::transform(transformer, program)
      } else {
        transformer.transform_program(program)
      };

      // Step 3: Minify
      let minifier_return = minify_options.clone().map(|options| {
        let minifier = Minifier::new(options);
        minifier.dce(&allocator, &mut program)
      });

      // Step 4: Generate output
      let codegen = Codegen::new()
        .with_options(CodegenOptions {
          source_map_path: source_map.then(|| std::path::PathBuf::from(path.as_str())),
          ..codegen_options.clone()
        })
        .with_scoping(minifier_return.and_then(|r| r.scoping));
      codegen_return.insert(path.to_string(), codegen.build(&program));
    }
    JsShakerReturn {
      codegen_return,
      diagnostics,
      fn_stats: fn_stats.map(|stats| stats.into_inner()),
      mangling_stats: mangling_stats.as_ref().map(|s| s.borrow().clone()),
    }
  } else {
    let allocator = Allocator::default();
    let config = allocator.alloc(config);
    config.normalize();

    let parsed = module::parse_source(&allocator, &vfs, &entry, config.jsx.is_enabled());
    let mut program = match parsed {
      Ok(parsed) => parsed.program,
      Err(error) => {
        return JsShakerReturn { diagnostics: BTreeSet::from([error]), ..Default::default() };
      }
    };
    if let Err(error) = module::checked_semantic(&entry, &program) {
      return JsShakerReturn { diagnostics: BTreeSet::from([error]), ..Default::default() };
    }
    let minifier_return = minify_options.map(|options| {
      let minifier = Minifier::new(options);
      minifier.dce(&allocator, &mut program)
    });
    let codegen = Codegen::new()
      .with_options(codegen_options.clone())
      .with_scoping(minifier_return.and_then(|r| r.scoping));
    let mut codegen_return = FxHashMap::default();
    codegen_return.insert(entry, codegen.build(&program));
    JsShakerReturn { codegen_return, ..Default::default() }
  }
}
