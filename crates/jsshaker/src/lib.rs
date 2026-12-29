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
  ast::{
    AstKind,
    ast::{BindingPattern, Expression},
  },
  codegen::{Codegen, CodegenOptions, CodegenReturn},
  minifier::{CompressOptions, Compressor, MinifierOptions, MinifierReturn},
  semantic::SemanticBuilder,
};
use oxc_mangler::Mangler;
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

  let entry = normalize_path::normalize_str(&entry);
  let allocator = Allocator::default();
  let config = allocator.alloc(config);
  config.normalize();
  let generate = |path: &str, mut program| {
    let minified = minify_options
      .clone()
      .map(|options| minify_dce_with_inferred_name_pins(&allocator, &mut program, options));
    let mut options = codegen_options.clone();
    if source_map {
      options.source_map_path = Some(path.into());
    }
    Codegen::new()
      .with_options(options)
      .with_scoping(minified.and_then(|r| r.scoping))
      .build(&program)
  };

  if config.enabled {
    // Step 1: Analyze
    let Analyzer {
      vfs,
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
      if let Some(module_id) = analyzer.parse_module(entry) {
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
      let program = if config.mangling == Some(true) {
        ManglerTransformer::transform(transformer, program)
      } else {
        transformer.transform_program(program)
      };

      codegen_return.insert(path.to_string(), generate(&path, program));
    }
    // Only a runtime import can tell whether these files are reachable. Emit
    // them without linking or shaking their imports and exports.
    for path in modules.opaque_candidates {
      if !codegen_return.contains_key(&path)
        && let Ok(parsed) = module::parse_source(&allocator, &*vfs, &path, config, false)
      {
        codegen_return.insert(path.clone(), generate(&path, parsed.program));
      }
    }
    JsShakerReturn {
      codegen_return,
      diagnostics,
      fn_stats: fn_stats.map(|stats| stats.into_inner()),
      mangling_stats: mangling_stats.as_ref().map(|s| s.borrow().clone()),
    }
  } else {
    let failed =
      |error| JsShakerReturn { diagnostics: BTreeSet::from([error]), ..Default::default() };
    let program = match module::parse_source(&allocator, &vfs, &entry, config, true) {
      Ok(parsed) => parsed.program,
      Err(error) => return failed(error),
    };
    if let Err(error) = module::checked_semantic(&entry, &program) {
      return failed(error);
    }
    let mut codegen_return = FxHashMap::default();
    let output = generate(&entry, program);
    codegen_return.insert(entry, output);
    JsShakerReturn { codegen_return, ..Default::default() }
  }
}

/// Run Oxc's DCE minifier pipeline while keeping parameter bindings whose
/// anonymous defaults acquire their `.name` from the binding identifier.
fn minify_dce_with_inferred_name_pins<'a>(
  allocator: &'a Allocator,
  program: &mut oxc::ast::ast::Program<'a>,
  options: MinifierOptions,
) -> MinifierReturn {
  let (stats, iterations) = options
    .compress
    .map(|options| {
      let semantic = SemanticBuilder::new().build(program).semantic;
      let stats = semantic.stats();
      let scoping = semantic.into_scoping();
      let compressor = Compressor::new(allocator);
      let options = CompressOptions {
        target: options.target,
        treeshake: options.treeshake,
        ..CompressOptions::dce()
      };
      let iterations = compressor.dead_code_elimination_with_scoping(program, scoping, options);
      (stats, iterations)
    })
    .unwrap_or_default();

  let (scoping, class_private_mappings) = options
    .mangle
    .map(|options| {
      let mut semantic = SemanticBuilder::new()
        .with_stats(stats)
        .with_scope_tree_child_ids(true)
        .build(program)
        .semantic;
      preserve_inferred_parameter_name_bindings(&mut semantic, options.keep_names);
      let result =
        Mangler::default().with_options(options).build_with_semantic(&mut semantic, program);
      (semantic.into_scoping(), result)
    })
    .map_or((None, None), |(scoping, mappings)| (Some(scoping), Some(mappings)));
  MinifierReturn { scoping, class_private_mappings, iterations }
}

fn preserve_inferred_parameter_name_bindings(
  semantic: &mut oxc::semantic::Semantic<'_>,
  keep_names: oxc_mangler::MangleOptionsKeepNames,
) {
  let mut symbols = rustc_hash::FxHashSet::default();
  for node in semantic.nodes().iter() {
    let AstKind::FormalParameter(parameter) = node.kind() else { continue };
    if let Some(initializer) = parameter.initializer.as_deref()
      && inferred_name_is_kept(initializer, keep_names)
      && let BindingPattern::BindingIdentifier(identifier) = &parameter.pattern
    {
      symbols.insert(identifier.symbol_id());
    }
    collect_inferred_binding_defaults(&parameter.pattern, keep_names, &mut symbols);
  }

  let scoping = semantic.scoping_mut();
  let root_scope = scoping.root_scope_id();
  for symbol in symbols {
    let name = scoping.symbol_name(symbol).to_string();
    let scope = scoping.symbol_scope_id(symbol);
    if scope == root_scope {
      continue;
    }
    scoping.remove_binding(scope, &name);
    if scoping.get_binding(root_scope, &name).is_none() {
      scoping.add_binding(root_scope, &name, symbol);
    }
    scoping.set_symbol_scope_id(symbol, root_scope);
  }
}

fn collect_inferred_binding_defaults(
  pattern: &BindingPattern<'_>,
  keep_names: oxc_mangler::MangleOptionsKeepNames,
  symbols: &mut rustc_hash::FxHashSet<oxc::semantic::SymbolId>,
) {
  match pattern {
    BindingPattern::BindingIdentifier(_) => {}
    BindingPattern::ObjectPattern(pattern) => {
      for property in &pattern.properties {
        collect_inferred_binding_defaults(&property.value, keep_names, symbols);
      }
      if let Some(rest) = &pattern.rest {
        collect_inferred_binding_defaults(&rest.argument, keep_names, symbols);
      }
    }
    BindingPattern::ArrayPattern(pattern) => {
      for element in &pattern.elements {
        if let Some(element) = element {
          collect_inferred_binding_defaults(element, keep_names, symbols);
        }
      }
      if let Some(rest) = &pattern.rest {
        collect_inferred_binding_defaults(&rest.argument, keep_names, symbols);
      }
    }
    BindingPattern::AssignmentPattern(pattern) => {
      if inferred_name_is_kept(&pattern.right, keep_names)
        && let BindingPattern::BindingIdentifier(identifier) = &pattern.left
      {
        symbols.insert(identifier.symbol_id());
      }
      collect_inferred_binding_defaults(&pattern.left, keep_names, symbols);
    }
  }
}

fn inferred_name_is_kept(
  expression: &Expression<'_>,
  keep_names: oxc_mangler::MangleOptionsKeepNames,
) -> bool {
  if !expression.is_anonymous_function_definition() {
    return false;
  }
  let is_class = matches!(expression.without_parentheses(), Expression::ClassExpression(_));
  (keep_names.class && is_class) || (keep_names.function && !is_class)
}
