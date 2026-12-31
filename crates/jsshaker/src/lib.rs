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
  allocator::{Allocator, Dummy},
  ast::{
    AstKind,
    ast::{BindingPattern, Expression, JSXElementName, Program},
  },
  codegen::{Codegen, CodegenOptions, CodegenReturn},
  mangler::Mangler,
  minifier::{Minifier, MinifierOptions},
  semantic::{Scoping, SemanticBuilder},
};
use rustc_hash::{FxHashMap, FxHashSet};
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
  let JsShakerOptions { vfs, mut config, minify_options, codegen_options, source_map } = options;

  let entry = normalize_path::normalize_str(&entry);
  config.normalize();
  let config = &config;
  let mut input: Box<dyn Vfs> = Box::new(vfs);
  let mut retry = None;
  loop {
    let allocator = Allocator::default();
    let generate = |path: &str, mut program| {
      let scoping =
        minify_options.clone().and_then(|options| minify(&allocator, &mut program, options));
      let mut options = codegen_options.clone();
      if source_map {
        options.source_map_path = Some(path.into());
      }
      Codegen::new().with_options(options).with_scoping(scoping).build(&program)
    };

    if !config.enabled {
      let failed =
        |error| JsShakerReturn { diagnostics: BTreeSet::from([error]), ..Default::default() };
      let source = match input.read_file(&entry) {
        Ok(source) => source,
        Err(error) => return failed(format!("[{entry}] {error}")),
      };
      let program = match module::parse_source(&allocator, &source, &entry, config, true) {
        Ok(program) => program,
        Err(error) => return failed(error),
      };
      if let Err(error) = module::checked_semantic(&entry, &program) {
        return failed(error);
      }
      let mut codegen_return = FxHashMap::default();
      let output = generate(&entry, program);
      codegen_return.insert(entry, output);
      return JsShakerReturn { codegen_return, ..Default::default() };
    }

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
      let mut analyzer = Analyzer::new_in(input, config, &allocator);
      if let Some(prototype_escaped) = retry {
        analyzer.summarize_callbacks = true;
        // Losing the inherited-property assumption can replay every
        // subscriber. Start conservative if the first pass already lost it.
        if prototype_escaped {
          analyzer.include(analyzer.builtins.object_prototype);
        }
      }
      if let Some(module_id) = analyzer.parse_module(entry.clone()) {
        if !analyzer.modules.has_deferred_imports {
          analyzer.exec_module(module_id);
          analyzer.post_analysis();
        }
        if analyzer.modules.has_deferred_imports {
          analyzer.link_deferred_graph();
        }
      }
      // Never transform a partially analyzed graph. On a resource limit,
      // discard the arena and try once with summaries inside callbacks.
      // Syntax, resolution and recursion errors are final.
      if analyzer.budget.exhausted && retry.is_none() {
        input = analyzer.vfs;
        retry = Some(analyzer.builtins.object_prototype.included.get());
        continue;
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
      // A deferred namespace can synchronously evaluate its graph on a
      // property read, including writes through cycles back into the reader.
      // Preserve the linked graph until we can model that evaluation point.
      let program = if modules.has_deferred_imports {
        transformer.clone_node(program)
      } else if config.mangling == Some(true) {
        ManglerTransformer::transform(transformer, program)
      } else {
        transformer.transform_program(program)
      };

      codegen_return.insert(path.to_string(), generate(&path, program));
    }
    // Invalid lazy targets must reject in the host, even with minification.
    // Build an empty CodegenReturn without inventing a source map.
    let verbatim = |code| {
      let mut output = Codegen::new().build(&Program::dummy(&allocator));
      output.code = code;
      output
    };
    for (path, code) in modules.rejected_sources {
      codegen_return.insert(path, verbatim(code));
    }
    // Only a runtime import can tell whether these files are reachable. Emit
    // them without linking or shaking their imports and exports.
    for path in modules.opaque_candidates {
      if !codegen_return.contains_key(&path)
        && let Ok(source) = vfs.read_file(&path)
      {
        let output = match module::parse_source(&allocator, &source, &path, config, false) {
          Ok(program) if module::checked_semantic(&path, &program).is_ok() => {
            generate(&path, program)
          }
          _ => verbatim(source),
        };
        codegen_return.insert(path, output);
      }
    }
    return JsShakerReturn {
      codegen_return,
      diagnostics,
      fn_stats: fn_stats.map(|stats| stats.into_inner()),
      mangling_stats: mangling_stats.as_ref().map(|s| s.borrow().clone()),
    };
  }
}

fn minify<'a>(
  allocator: &'a Allocator,
  program: &mut Program<'a>,
  mut options: MinifierOptions,
) -> Option<Scoping> {
  let mangle = options.mangle.take();
  Minifier::new(options).dce(allocator, program);
  let mangle = mangle?;

  let mut semantic = SemanticBuilder::new().with_scope_tree_child_ids(true).build(program).semantic;
  let (scoping, nodes) = semantic.scoping_mut_and_nodes();
  let root = scoping.root_scope_id();
  let mut component_tags = FxHashSet::default();
  for node in nodes.iter() {
    if let AstKind::JSXOpeningElement(element) = node.kind()
      && let JSXElementName::IdentifierReference(id) = &element.name
      && let Some(symbol) = scoping.get_reference(id.reference_id()).symbol_id()
    {
      component_tags.insert(symbol);
    }

    // Oxc 0.107 moves catch bindings into the body after resolving the
    // parameter. For mangling, allocate both sets of names together in
    // the parameter scope where computed keys and defaults read outer names.
    if let AstKind::CatchClause(c) = node.kind()
      && c.param.as_ref().is_some_and(|p| !p.pattern.is_binding_identifier())
    {
      let body = c.body.scope_id();
      let scope = c.scope_id();
      let bindings: Vec<_> = scoping.iter_bindings_in(body).collect();
      for symbol in bindings {
        let name = scoping.symbol_name(symbol).to_owned();
        scoping.move_binding(body, scope, &name);
        scoping.set_symbol_scope_id(symbol, scope);
      }
    }

    // Oxc's keep_names misses parameter defaults. Reserve inferred
    // names like top-level bindings in the mangler's private scope table.
    if mangle.top_level {
      continue;
    }
    let (pattern, init) = match node.kind() {
      AstKind::FormalParameter(p) => (&p.pattern, p.initializer.as_deref()),
      AstKind::AssignmentPattern(p) => (&p.left, Some(&p.right)),
      _ => continue,
    };
    let (BindingPattern::BindingIdentifier(id), Some(init)) = (pattern, init) else { continue };
    let keep = match init.without_parentheses() {
      Expression::ClassExpression(c) => mangle.keep_names.class && c.id.is_none(),
      Expression::FunctionExpression(f) => mangle.keep_names.function && f.id.is_none(),
      Expression::ArrowFunctionExpression(_) => mangle.keep_names.function,
      _ => false,
    };
    if keep {
      let symbol = id.symbol_id();
      let scope = scoping.symbol_scope_id(symbol);
      if scope != root {
        scoping.remove_binding(scope, id.name.as_str());
        if scoping.get_binding(root, id.name.as_str()).is_none() {
          scoping.add_binding(root, id.name.as_str(), symbol);
        }
        scoping.set_symbol_scope_id(symbol, root);
      }
    }
  }
  Mangler::default().with_options(mangle).build_with_semantic(&mut semantic, program);
  let mut scoping = semantic.into_scoping();
  if !component_tags.is_empty() {
    // A lowercase bare tag is an intrinsic element. Prefix only those
    // mangled bindings and avoid capturing existing names in any scope.
    let reserved: FxHashSet<_> =
      scoping.symbol_names().filter(|name| name.starts_with('_')).map(str::to_owned).collect();
    for symbol in component_tags {
      let name = scoping.symbol_name(symbol);
      if name.as_bytes()[0].is_ascii_lowercase() {
        let mut tag = format!("_{name}");
        while reserved.contains(&tag)
          || scoping.root_unresolved_references().contains_key(tag.as_str())
        {
          tag.insert(0, '_');
        }
        scoping.set_symbol_name(symbol, &tag);
      }
    }
  }
  Some(scoping)
}
