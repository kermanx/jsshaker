use std::mem;

use line_index::LineIndex;
use oxc::{
  allocator::{Allocator, FromIn},
  ast::ast::{Program, Statement},
  parser::{Parser, ParserReturn},
  semantic::{Semantic, SemanticBuilder, SymbolId},
  span::{Atom, SourceType},
};
use oxc_index::{IndexVec, define_index_type};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
  analyzer::Analyzer,
  dep::{CustomDepTrait, DepAtom},
  entity::Entity,
  scope::{CfScopeKind, VariableScopeId, call_scope::CallScope, variable_scope::EntityOrTDZ},
  utils::{CalleeInfo, CalleeNode, ast::AstKind2},
  value::module_object::ModuleObjectValue,
};

fn input_error(path: &str, source: &str, error: &oxc::diagnostics::OxcDiagnostic) -> String {
  if let Some(label) = error.labels.as_ref().and_then(|labels| labels.first()) {
    let pos = LineIndex::new(source).line_col((label.offset() as u32).into());
    format!("[{path}:{}:{}] {error}", pos.line + 1, pos.col + 1)
  } else {
    format!("[{path}] {error}")
  }
}

pub(crate) fn parse_source<'a>(
  allocator: &'a Allocator,
  vfs: &dyn crate::vfs::Vfs,
  path: &str,
  config: &crate::TreeShakeConfig,
  entry: bool,
) -> Result<ParserReturn<'a>, String> {
  let source = vfs.read_file(path).map_err(|error| format!("[{path}] {error}"))?;
  let source = allocator.alloc_str(&source);
  let source_type =
    SourceType::mjs().with_script(config.script && entry).with_jsx(config.jsx.is_enabled());
  let parsed = Parser::new(allocator, source, source_type).parse();
  if let Some(error) = parsed.errors.first() {
    return Err(input_error(path, source, error));
  }
  Ok(parsed)
}

pub(crate) fn checked_semantic<'a>(
  path: &str,
  program: &'a Program<'a>,
) -> Result<Semantic<'a>, String> {
  let result = SemanticBuilder::new().with_check_syntax_error(true).build(program);
  if let Some(error) = result.errors.first() {
    return Err(input_error(path, program.source_text, error));
  }
  Ok(result.semantic)
}

#[derive(Debug, Clone, Copy)]
pub enum ExportedValue<'a> {
  Variable(SymbolId, DepAtom),
  Value(EntityOrTDZ<'a>, DepAtom),
  ReExport(ModuleId, Atom<'a>, DepAtom),
  Unknown(DepAtom),
}

impl<'a> ExportedValue<'a> {
  pub fn dep(&self) -> DepAtom {
    match self {
      ExportedValue::Variable(_, dep)
      | ExportedValue::Value(_, dep)
      | ExportedValue::ReExport(_, _, dep)
      | ExportedValue::Unknown(dep) => *dep,
    }
  }
}

pub struct ModuleInfo<'a> {
  pub id: ModuleId,
  pub path: Atom<'a>,
  pub line_index: LineIndex,
  pub program: &'a Program<'a>,
  pub semantic: Semantic<'a>,
  pub callee: CalleeInfo<'a>,
  pub call_id: DepAtom,

  pub readonly_symbol_cache: FxHashMap<SymbolId, bool>,

  resolutions: FxHashMap<Atom<'a>, Option<ModuleId>>,
  dependencies: Vec<ModuleId>,
  pub named_exports: FxHashMap<Atom<'a>, ExportedValue<'a>>,
  pub imports: FxHashMap<SymbolId, ExportedValue<'a>>,
  pub reexport_all: FxHashSet<ModuleId>,
  pub reexport_unknown: bool,
  pub exports_included: bool,

  pub import_meta: Entity<'a>,
  pub module_object: Entity<'a>,
  evaluation: Evaluation,
  dynamic: bool,
  pub variable_scope: VariableScopeId,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Evaluation {
  Pending,
  Evaluating,
  Evaluated,
}

impl ModuleInfo<'_> {
  pub(crate) fn resolved(&self, specifier: &str) -> Option<ModuleId> {
    self.resolutions.get(specifier).copied().flatten()
  }
}

define_index_type! {
  pub struct ModuleId = u32;
}

#[derive(Default)]
pub struct Modules<'a> {
  pub modules: IndexVec<ModuleId, ModuleInfo<'a>>,
  paths: FxHashMap<String, ModuleId>,
  pub(crate) dynamic_imports: Vec<ModuleId>,
}

impl<'a> Analyzer<'a> {
  pub fn set_current_module(&mut self, module_id: ModuleId) -> ModuleId {
    mem::replace(&mut self.current_module, module_id)
  }

  pub fn module_info(&self) -> &ModuleInfo<'a> {
    &self.modules.modules[self.current_module]
  }

  pub fn module_info_mut(&mut self) -> &mut ModuleInfo<'a> {
    &mut self.modules.modules[self.current_module]
  }

  pub fn semantic<'b>(&'b self) -> &'b Semantic<'a> {
    &self.module_info().semantic
  }

  pub fn line_index(&self) -> &LineIndex {
    &self.module_info().line_index
  }

  pub fn is_readonly_symbol(&mut self, module: ModuleId, symbol_id: SymbolId) -> bool {
    let ModuleInfo { readonly_symbol_cache, semantic, .. } = &mut self.modules.modules[module];
    *readonly_symbol_cache
      .entry(symbol_id)
      .or_insert_with(|| !semantic.symbol_references(symbol_id).any(|r| r.is_write()))
  }

  fn resolve_import(&mut self, importer: ModuleId, name: Atom<'a>) -> Option<ModuleId> {
    let module = &self.modules.modules[importer];
    if let Some(id) = module.resolutions.get(&name) {
      return *id;
    }
    let resolved = match self.vfs.resolve_module(&module.path, &name) {
      Ok(Some(path)) => self.load_module(path),
      Ok(None) => None,
      Err(error) => {
        self.abort_analysis(error.to_string());
        None
      }
    };
    self.modules.modules[importer].resolutions.insert(name, resolved);
    resolved
  }

  pub fn parse_module(&mut self, path: String) -> Option<ModuleId> {
    let first = self.modules.modules.len();
    let id = self.load_module(path)?;
    self.link_modules(first);
    (!self.analysis_aborted()).then_some(id)
  }

  pub(crate) fn queue_dynamic_import(&mut self, name: Atom<'a>) {
    let first = self.modules.modules.len();
    let Some(id) = self.resolve_import(self.current_module, name) else { return };
    self.link_modules(first);
    let module = &mut self.modules.modules[id];
    if !module.dynamic {
      module.dynamic = true;
      self.modules.dynamic_imports.push(id);
    }
  }

  fn load_module(&mut self, path: String) -> Option<ModuleId> {
    if let Some(module_id) = self.modules.paths.get(path.as_str()) {
      return Some(*module_id);
    }

    let parsed =
      parse_source(self.allocator, &*self.vfs, &path, self.config, self.modules.modules.is_empty())
        .map_err(|error| self.abort_analysis(error))
        .ok()?;
    let program = &*self.allocator.alloc(parsed.program);
    let semantic =
      checked_semantic(&path, program).map_err(|error| self.abort_analysis(error)).ok()?;
    let line_index = LineIndex::new(program.source_text);
    let module_id = ModuleId::from_usize(self.modules.modules.len());
    // A module has no lexical parent, including when import() is inside a function.
    let caller = self.replace_variable_scope(None);
    let variable_scope = self.push_variable_scope();
    self.variable_scope_mut().this = Some(self.factory.unknown);
    self.pop_variable_scope();
    self.replace_variable_scope(caller);
    let import_meta = self.create_import_meta();
    let callee = CalleeInfo {
      module_id,
      node: CalleeNode::Module,
      instance_id: self.factory.alloc_instance_id(),
      debug_name: "<Module>",
    };
    self.modules.modules.push(ModuleInfo {
      id: module_id,
      path: Atom::from_in(path.clone(), self.allocator),
      line_index,
      program,
      semantic,
      callee,
      call_id: DepAtom::from_counter(),
      readonly_symbol_cache: Default::default(),
      resolutions: Default::default(),
      dependencies: vec![],
      named_exports: Default::default(),
      imports: Default::default(),
      reexport_all: Default::default(),
      reexport_unknown: false,
      exports_included: false,
      import_meta,
      module_object: self.factory.alloc(ModuleObjectValue::new(module_id)).into(),
      evaluation: Evaluation::Pending,
      dynamic: false,
      variable_scope,
    });
    self.modules.paths.insert(path, module_id);
    Some(module_id)
  }

  // Grow the table in place. Every new module gets exactly one declaration pass,
  // including when a cyclic dependency reaches a module that is still being linked.
  fn link_modules(&mut self, mut next: usize) {
    while next < self.modules.modules.len() && !self.analysis_aborted() {
      let id = ModuleId::from_usize(next);
      next += 1;
      let program = self.modules.modules[id].program;
      let mut seen = FxHashSet::default();
      for node in &program.body {
        let source = match node {
          Statement::ImportDeclaration(node) => &node.source,
          Statement::ExportAllDeclaration(node) => &node.source,
          Statement::ExportNamedDeclaration(node) => {
            let Some(source) = &node.source else { continue };
            source
          }
          _ => continue,
        };
        if let Some(target) = self.resolve_import(id, source.value)
          && seen.insert(target)
        {
          self.modules.modules[id].dependencies.push(target);
        }
        if self.analysis_aborted() {
          return;
        }
      }
      self.in_module(id, |analyzer, program| {
        for node in &program.body {
          analyzer.declare_statement(node);
        }
        analyzer.declare_module_hoisted_vars(program, analyzer.module_info().variable_scope);
      });
    }
  }

  fn in_module(&mut self, id: ModuleId, run: impl FnOnce(&mut Self, &'a Program<'a>)) {
    let module = &self.modules.modules[id];
    let (scope, callee, program) = (module.variable_scope, module.callee, module.program);
    let caller = self.set_current_module(id);
    let previous = self.replace_variable_scope(Some(scope));
    let depth = self.push_cf_scope(CfScopeKind::Module, false);
    self.scoping.call.push(CallScope::new_in(
      AstKind2::ENVIRONMENT,
      callee,
      caller,
      previous,
      depth,
      scope,
      true,
      false,
    ));
    run(self, program);
    self.scoping.call.pop();
    self.pop_cf_scope();
    self.replace_variable_scope(previous);
    self.set_current_module(caller);
  }

  pub fn exec_module(&mut self, entry: ModuleId) {
    // Depth first, in source order. An edge to an active module is a cycle,
    // not a second request to initialize that module.
    let mut stack = vec![(entry, false)];
    while let Some((id, finish)) = stack.pop() {
      if self.analysis_aborted() {
        return;
      }
      let module = &mut self.modules.modules[id];
      if finish {
        self.in_module(id, |analyzer, program| {
          for node in &program.body {
            analyzer.init_statement(node);
          }
        });
        self.modules.modules[id].evaluation = Evaluation::Evaluated;
      } else if module.evaluation == Evaluation::Pending {
        module.evaluation = Evaluation::Evaluating;
        stack.push((id, true));
        stack.extend(module.dependencies.iter().rev().map(|dep| (*dep, false)));
      }
    }
  }

  pub fn include_exports(&mut self, module_id: ModuleId) {
    let module = &mut self.modules.modules[module_id];
    if module.exports_included {
      return;
    }
    module.exports_included = true;

    let call_id = module.call_id;
    let named_exports = module.named_exports.values().copied().collect::<Vec<_>>();
    let reexport_all = module.reexport_all.iter().copied().collect::<Vec<_>>();
    self.include(call_id);
    for named_export in named_exports {
      let value = self.read_export(module_id, named_export, true, &mut Default::default());
      self.include(value);
    }
    for reexport_module_id in reexport_all {
      self.include_exports(reexport_module_id);
    }
  }

  pub(crate) fn read_export(
    &mut self,
    module_id: ModuleId,
    export: ExportedValue<'a>,
    escaping: bool,
    searched: &mut FxHashSet<(ModuleId, Atom<'a>)>,
  ) -> EntityOrTDZ<'a> {
    let value = match export {
      ExportedValue::Variable(symbol, _) => {
        let module = &self.modules.modules[module_id];
        if let Some(&import) = module.imports.get(&symbol) {
          // An imported local re-exported with `export { local as alias }`.
          self.read_export(module_id, import, escaping, searched)
        } else {
          let scope = module.variable_scope;
          if escaping
            && (module.evaluation != Evaluation::Evaluated
              || !self.is_readonly_symbol(module_id, symbol))
          {
            // External consumers can observe future writes as well as the current value.
            self.include_on_scope(scope, symbol);
            Some(self.factory.unknown)
          } else {
            self.read_on_scope(module_id, scope, symbol).unwrap()
          }
        }
      }
      ExportedValue::Value(value, _) => {
        if value.is_none() && !escaping {
          self.handle_tdz();
        }
        value
      }
      ExportedValue::ReExport(module, name, _) => {
        self.resolve_export(module, name, escaping, searched).unwrap_or(Some(self.factory.unknown))
      }
      ExportedValue::Unknown(_) => Some(self.factory.unknown),
    };
    if let Some(value) = value {
      Some(self.factory.computed(value, export.dep()))
    } else {
      // Keep the entire import/export chain for a read that throws during initialization.
      self.include(export.dep());
      None
    }
  }

  pub fn get_export_value_by_name(
    &mut self,
    module_id: ModuleId,
    name: Atom<'a>,
    searched: &mut FxHashSet<(ModuleId, Atom<'a>)>,
  ) -> Option<Entity<'a>> {
    self
      .resolve_export(module_id, name, false, searched)
      .map(|value| value.unwrap_or(self.factory.unknown))
  }

  fn resolve_export(
    &mut self,
    module_id: ModuleId,
    name: Atom<'a>,
    escaping: bool,
    searched: &mut FxHashSet<(ModuleId, Atom<'a>)>,
  ) -> Option<EntityOrTDZ<'a>> {
    // A re-export cycle can revisit a module under a different name.
    if !searched.insert((module_id, name)) {
      return None;
    }
    let module = &self.modules.modules[module_id];
    if let Some(&export) = module.named_exports.get(&name) {
      return Some(self.read_export(module_id, export, escaping, searched));
    }
    if name != "default" {
      for source in module.reexport_all.clone() {
        if let Some(value) = self.resolve_export(source, name, escaping, searched) {
          return Some(value);
        }
      }
    }
    None
  }

  pub fn does_module_reexport_unknown(
    &self,
    module_id: ModuleId,
    searched: &mut FxHashSet<ModuleId>,
  ) -> bool {
    if !searched.insert(module_id) {
      return false;
    }
    let module = &self.modules.modules[module_id];
    if module.reexport_unknown {
      return true;
    }
    for reexport_module_id in module.reexport_all.iter() {
      if self.does_module_reexport_unknown(*reexport_module_id, searched) {
        return true;
      }
    }
    false
  }

  pub fn get_exported_keys(
    &self,
    module_id: ModuleId,
    searched: &mut FxHashSet<ModuleId>,
  ) -> Vec<Entity<'a>> {
    let include_default = searched.is_empty();
    if !searched.insert(module_id) {
      return vec![];
    }
    let module = &self.modules.modules[module_id];
    let mut keys = vec![];
    for reexport_module_id in module.reexport_all.iter() {
      let reexported_keys = self.get_exported_keys(*reexport_module_id, searched);
      for key in reexported_keys {
        keys.push(key);
      }
    }
    for (name, value) in &module.named_exports {
      if !include_default && name == "default" {
        continue;
      }
      keys.push(
        self
          .factory
          .computed(self.factory.unmangable_string(&*self.factory.alloc(*name)), value.dep()),
      );
    }
    keys
  }
}

impl CustomDepTrait<'_> for ModuleId {
  fn include(&self, analyzer: &mut Analyzer) {
    analyzer.include_exports(*self);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{TreeShakeConfig, vfs::MultiModuleFs};

  #[test]
  fn repeated_imports_share_one_evaluation() {
    let files = MultiModuleFs(
      [
        (
          "e.js".into(),
          "import './d.js'; import('./d.js'); import('./d.js'); import('./a/../d.js')".into(),
        ),
        ("d.js".into(), "export const value = 1".into()),
      ]
      .into(),
    );
    let allocator = Allocator::default();
    let config = TreeShakeConfig::recommended();
    let mut analyzer = Analyzer::new_in(Box::new(files), &config, &allocator);
    let entry = analyzer.parse_module("e.js".into()).unwrap();
    analyzer.exec_module(entry);
    let graph = &analyzer.modules;
    insta::assert_snapshot!(format!(
      "modules={}, specifiers={}, dependencies={}, queued={}",
      graph.modules.len(), graph.modules[entry].resolutions.len(),
      graph.modules[entry].dependencies.len(), graph.dynamic_imports.len()
    ), @"modules=2, specifiers=2, dependencies=1, queued=1");
  }
}
