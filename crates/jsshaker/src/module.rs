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

  pub resolved_imports: FxHashMap<Atom<'a>, ModuleId>,
  pub named_exports: FxHashMap<Atom<'a>, ExportedValue<'a>>,
  pub imports: FxHashMap<SymbolId, ExportedValue<'a>>,
  pub reexport_all: FxHashSet<ModuleId>,
  pub reexport_unknown: bool,
  pub exports_included: bool,

  pub import_meta: Entity<'a>,
  pub module_object: Entity<'a>,
  pub initializing: bool,
  pub initialized: bool,
  pub variable_scope: VariableScopeId,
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

  pub fn resolve_and_parse_module(&mut self, specifier: &str) -> Option<ModuleId> {
    if self.analysis_aborted() {
      return None;
    }
    match self.vfs.resolve_module(&self.module_info().path, specifier) {
      Ok(Some(path)) => self.parse_module(path),
      Ok(None) => None,
      Err(error) => {
        self.abort_analysis(error.to_string());
        None
      }
    }
  }

  pub fn parse_module(&mut self, path: String) -> Option<ModuleId> {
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
    let variable_scope = self.push_variable_scope();
    self.variable_scope_mut().this = Some(self.factory.unknown);
    let import_meta = self.create_import_meta();
    let callee = CalleeInfo {
      module_id,
      node: CalleeNode::Module,
      instance_id: self.factory.alloc_instance_id(),
      debug_name: "<Module>",
    };
    let cf_scope_depth =
      self.push_cf_scope_with_deps(CfScopeKind::Module, self.factory.vec(), false);
    self.modules.modules.push(ModuleInfo {
      id: module_id,
      path: Atom::from_in(path.clone(), self.allocator),
      line_index,
      program,
      semantic,
      callee,
      call_id: DepAtom::from_counter(),
      readonly_symbol_cache: Default::default(),
      resolved_imports: Default::default(),
      named_exports: Default::default(),
      imports: Default::default(),
      reexport_all: Default::default(),
      reexport_unknown: false,
      exports_included: false,
      import_meta,
      module_object: self.factory.alloc(ModuleObjectValue::new(module_id)).into(),
      initializing: false,
      initialized: false,
      variable_scope,
    });
    self.modules.paths.insert(path.clone(), module_id);

    let old_module = self.set_current_module(module_id);
    for specifier in parsed.module_record.requested_modules.keys() {
      if let Some(id) = self.resolve_and_parse_module(specifier) {
        self.module_info_mut().resolved_imports.insert(*specifier, id);
      }
    }

    self.scoping.call.push(CallScope::new_in(
      AstKind2::ENVIRONMENT,
      callee,
      old_module,
      None,
      cf_scope_depth,
      variable_scope,
      true,
      false,
    ));
    if !self.analysis_aborted() {
      for node in &program.body {
        self.declare_statement(node);
      }
      self.declare_module_hoisted_vars(program, variable_scope);
    }
    self.scoping.call.pop();
    self.pop_variable_scope();
    self.pop_cf_scope();
    self.set_current_module(old_module);

    (!self.analysis_aborted()).then_some(module_id)
  }

  pub fn exec_module(&mut self, module_id: ModuleId) {
    let module = &mut self.modules.modules[module_id];
    if module.initialized || module.initializing {
      return;
    }
    module.initializing = true;
    let variable_scope = module.variable_scope;
    let callee = module.callee;
    let program = module.program;

    let old_module = self.set_current_module(module_id);
    let old_variable_scope = self.replace_variable_scope(Some(variable_scope));
    let cf_scope_depth = self.scoping.cf.current_depth();
    self.scoping.call.push(CallScope::new_in(
      AstKind2::ENVIRONMENT,
      callee,
      old_module,
      None,
      cf_scope_depth,
      variable_scope,
      true,
      false,
    ));

    // First pass: handle imports and exports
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
      if let Some(&resolved) = self.module_info().resolved_imports.get(&source.value) {
        self.exec_module(resolved);
      }
    }

    // Second pass: initialize statements
    for node in &program.body {
      self.init_statement(node);
    }

    self.scoping.call.pop();

    let module = self.module_info_mut();
    module.initializing = false;
    module.initialized = true;

    self.replace_variable_scope(old_variable_scope);
    self.set_current_module(old_module);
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
          if escaping && (!module.initialized || !self.is_readonly_symbol(module_id, symbol)) {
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
