mod chains;
mod exports;

use std::{cell::RefCell, collections::VecDeque, mem};

use line_index::LineIndex;
use oxc::{
  allocator::{Allocator, FromIn, TakeIn},
  ast::{
    AstBuilder, AstKind,
    ast::{
      AssignmentExpression, AssignmentOperator, AssignmentTarget, AssignmentTargetWithDefault,
      Expression, ImportExpression, ImportOrExportKind, ImportPhase, NumberBase,
      ObjectPropertyKind, Program, PropertyKind, Statement, VariableDeclarationKind, WithClause,
    },
  },
  parser::Parser,
  semantic::{ScopeId, Semantic, SemanticBuilder, SymbolId},
  span::{Atom, GetSpan, SPAN, SourceType},
};
use oxc_ast_visit::{VisitMut, walk_mut};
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

// A classic script's top-level var and function declarations are properties
// of the global object. An observed property must keep its live binding.
#[derive(Debug, Clone, Copy)]
struct ScriptBinding(VariableScopeId, SymbolId);

impl CustomDepTrait<'_> for ScriptBinding {
  fn include(&self, analyzer: &mut Analyzer<'_>) {
    analyzer.include_on_scope(self.0, self.1);
  }
}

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
  source: &str,
  path: &str,
  config: &crate::TreeShakeConfig,
  entry: bool,
) -> Result<Program<'a>, String> {
  let source = allocator.alloc_str(source);
  let source_type =
    SourceType::mjs().with_script(config.script && entry).with_jsx(config.jsx.is_enabled());
  let mut parsed = Parser::new(allocator, source, source_type).parse();
  if let Some(error) = parsed.errors.first() {
    return Err(input_error(path, source, error));
  }
  PreserveAssignmentNames(AstBuilder::new(allocator)).visit_program(&mut parsed.program);
  normalize_attributed_reexports(AstBuilder::new(allocator), &mut parsed.program);
  Ok(parsed.program)
}

// Oxc omits attributes from named re-exports. Lower them before analysis
// so even opaque dynamic targets and deferred graphs keep host validation.
fn normalize_attributed_reexports<'a>(ast: AstBuilder<'a>, program: &mut Program<'a>) {
  let needs_import = |s: &Statement<'a>| matches!(s, Statement::ExportNamedDeclaration(e) if has_attributes(e.with_clause.as_deref()));
  if !program.body.iter().any(needs_import) {
    return;
  }
  let symbols = SemanticBuilder::new().build(program).semantic.into_scoping();
  let mut names = (0..).map(|i| format!("__jsshaker_reexport_{i}")).filter(|n| {
    symbols.get_root_binding(n).is_none()
      && !symbols.root_unresolved_references().contains_key(n.as_str())
  });
  for mut statement in program.body.take_in(ast) {
    if let Statement::ExportNamedDeclaration(export) = &mut statement
      && has_attributes(export.with_clause.as_deref())
      && let Some(source) = export.source.take()
    {
      let mut imports = ast.vec();
      for spec in &mut export.specifiers {
        let name = ast.atom(&names.next().unwrap());
        let local = ast.module_export_name_identifier_reference(spec.span, name);
        imports.push(ast.import_declaration_specifier_import_specifier(
          spec.span,
          mem::replace(&mut spec.local, local),
          ast.binding_identifier(spec.span, name),
          spec.export_kind,
        ));
      }
      program.body.push(
        ast
          .module_declaration_import_declaration(
            export.span,
            (!imports.is_empty()).then_some(imports),
            source,
            None,
            export.with_clause.take(),
            ImportOrExportKind::Value,
          )
          .into(),
      );
      if export.specifiers.is_empty() {
        continue;
      }
    }
    program.body.push(statement);
  }
}

// Oxc drops parentheses around assignment targets, but only a bare identifier
// names an anonymous RHS. Normalize (x) = () => {} to x = (0, () => {})
// before analysis so even paths that skip transformation keep the empty name.
struct PreserveAssignmentNames<'a>(AstBuilder<'a>);

impl<'a> PreserveAssignmentNames<'a> {
  fn normalize(&self, start: u32, target: &AssignmentTarget<'a>, init: &mut Expression<'a>) {
    if let AssignmentTarget::AssignmentTargetIdentifier(id) = target
      && start < id.span.start
      && init.is_anonymous_function_definition()
    {
      let ast = self.0;
      let value = init.take_in(ast);
      let zero = ast.expression_numeric_literal(SPAN, 0.0, None, NumberBase::Decimal);
      *init = ast.expression_sequence(value.span(), ast.vec_from_array([zero, value]));
    }
  }
}

impl<'a> VisitMut<'a> for PreserveAssignmentNames<'a> {
  fn visit_assignment_expression(&mut self, node: &mut AssignmentExpression<'a>) {
    walk_mut::walk_assignment_expression(self, node);
    if node.operator == AssignmentOperator::Assign || node.operator.is_logical() {
      self.normalize(node.span.start, &node.left, &mut node.right);
    }
  }

  fn visit_assignment_target_with_default(&mut self, node: &mut AssignmentTargetWithDefault<'a>) {
    walk_mut::walk_assignment_target_with_default(self, node);
    self.normalize(node.span.start, &node.binding, &mut node.init);
  }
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
  Namespace(ModuleId, DepAtom),
  Unknown(DepAtom),
}

impl<'a> ExportedValue<'a> {
  pub fn dep(&self) -> DepAtom {
    match self {
      ExportedValue::Variable(_, dep)
      | ExportedValue::Value(_, dep)
      | ExportedValue::ReExport(_, _, dep)
      | ExportedValue::Namespace(_, dep)
      | ExportedValue::Unknown(dep) => *dep,
    }
  }
}

pub struct ModuleInfo<'a> {
  pub id: ModuleId,
  pub path: Atom<'a>,
  url_variant: Option<Atom<'a>>,
  pub line_index: LineIndex,
  pub program: &'a Program<'a>,
  pub semantic: Semantic<'a>,
  pub callee: CalleeInfo<'a>,
  pub call_id: DepAtom,

  pub(crate) long_chains: FxHashSet<ScopeId>,
  pub readonly_symbol_cache: FxHashMap<SymbolId, bool>,

  resolutions: FxHashMap<Atom<'a>, Option<ModuleId>>,
  dependencies: Vec<ModuleId>,
  pub named_exports: FxHashMap<Atom<'a>, ExportedValue<'a>>,
  pub imports: FxHashMap<SymbolId, ExportedValue<'a>>,
  pub reexport_all: FxHashSet<ModuleId>,
  pub reexport_unknown: bool,
  pub exports_included: bool,
  async_observable: bool,
  async_evaluation: bool,
  lazy_root: Option<ModuleId>,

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

impl<'a> ModuleInfo<'a> {
  fn dynamic_requests(&self) -> impl Iterator<Item = &'a Expression<'a>> + '_ {
    self.semantic.nodes().iter().filter_map(|node| match node.kind() {
      AstKind::ImportExpression(expr) if !host_import(expr) => Some(&expr.source),
      _ => None,
    })
  }

  pub(crate) fn resolved(
    &self,
    specifier: &str,
    clause: Option<&WithClause<'_>>,
  ) -> Option<ModuleId> {
    if has_attributes(clause) {
      return None;
    }
    self.resolutions.get(specifier).copied().flatten()
  }
}

pub(crate) fn has_attributes(clause: Option<&WithClause<'_>>) -> bool {
  clause.is_some_and(|clause| !clause.with_entries.is_empty())
}

// Only an unambiguous literal JSON request rules out JS candidates. An
// arbitrary options expression might still evaluate to undefined or {}.
pub(crate) fn host_import(node: &ImportExpression<'_>) -> bool {
  fn field<'a>(expr: &'a Expression<'a>, name: &str) -> Option<&'a Expression<'a>> {
    let Expression::ObjectExpression(object) = expr else { return None };
    let [ObjectPropertyKind::ObjectProperty(prop)] = object.properties.as_slice() else {
      return None;
    };
    (!prop.computed && prop.key.is_specific_static_name(name)).then_some(&prop.value)
  }
  node.phase == Some(ImportPhase::Source)
    || matches!(
      node.options.as_ref().and_then(|v| field(v, "with")).and_then(|v| field(v, "type")),
      Some(Expression::StringLiteral(s)) if s.value == "json"
    )
}

define_index_type! {
  pub struct ModuleId = u32;
}

#[derive(Default)]
pub struct Modules<'a> {
  pub modules: IndexVec<ModuleId, ModuleInfo<'a>>,
  paths: FxHashMap<String, ModuleId>,
  links: RefCell<FxHashMap<(ModuleId, Atom<'a>), exports::Link<'a>>>,
  pub(crate) dynamic_imports: VecDeque<ModuleId>,
  has_async_work: bool,
  pub(crate) preserve_graph: bool,
  pub(crate) dynamic_patterns: FxHashSet<DepAtom>,
  pub(crate) opaque_candidates: Vec<String>,
  pub(crate) rejected_sources: FxHashMap<String, String>,
}

impl Modules<'_> {
  // A private static dependency initializes with its importer, even inside
  // a lazy graph. Only cross a new boundary at an independently reachable
  // module. Keep separate boundaries for cycles and undiscovered imports.
  pub(crate) fn group_lazy_dependencies(&mut self) {
    let mut paths = IndexVec::from_vec(vec![(0usize, None); self.modules.len()]);
    for module in &self.modules {
      for source in module.dynamic_requests() {
        let Expression::StringLiteral(name) = source else { return };
        if !module.resolved(&name.value, None).is_some_and(|id| self.modules[id].dynamic) {
          return;
        }
      }
      if module.lazy_root.is_some() {
        for &dep in &module.dependencies {
          paths[dep].0 += 1;
        }
      }
    }

    let mut ready = self
      .modules
      .iter()
      .filter_map(|m| (m.lazy_root.is_some() && paths[m.id].0 == 0).then_some(m.id))
      .collect::<Vec<_>>();
    while let Some(id) = ready.pop() {
      let module = &mut self.modules[id];
      let Some(mut root) = module.lazy_root else { continue };
      if !module.dynamic
        && let Some(parent) = paths[id].1
      {
        root = parent;
        module.lazy_root = Some(root);
      }
      for &dep in &module.dependencies {
        let (count, source) = &mut paths[dep];
        *source = Some(match *source {
          Some(previous) if previous != root => dep,
          _ => root,
        });
        *count -= 1;
        if *count == 0 {
          ready.push(dep);
        }
      }
    }
  }
}

// A missing or invalid request in a lazy graph rejects import() at run time.
// Other I/O failures still mean the compiler could not inspect the input.
fn is_request_error(error: &std::io::Error) -> bool {
  use std::io::ErrorKind;
  matches!(
    error.kind(),
    ErrorKind::NotFound
      | ErrorKind::InvalidInput
      | ErrorKind::IsADirectory
      | ErrorKind::NotADirectory
  )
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

  fn resolve_import(
    &mut self,
    importer: ModuleId,
    name: Atom<'a>,
    dynamic: bool,
  ) -> Option<ModuleId> {
    let module = &self.modules.modules[importer];
    if let Some(id) = module.resolutions.get(&name) {
      return *id;
    }
    // A static dependency below a dynamic entry also fails at import() time.
    let lazy = dynamic || module.lazy_root.is_some();
    let resolved = match self.vfs.resolve_module(&module.path, &name) {
      // A JSON asset stays with the host, which also validates missing attributes.
      Ok(Some(path)) if path.ends_with(".json") => None,
      Ok(Some(path)) => {
        let variant = name.contains(['?', '#', '%']).then_some(name);
        self.load_module(path, lazy, variant)
      }
      Ok(None) => None,
      Err(error) if lazy && is_request_error(&error) => None,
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
    let id = self.load_module(path, false, None)?;
    self.link_modules(first);
    (!self.analysis_aborted()).then_some(id)
  }

  // When deferred evaluation or distinct URLs prevent us from predicting execution order,
  // a dynamic request in an apparently dead branch can still be reached.
  // Follow literal requests once and retain indexed candidates for unknowns.
  pub(crate) fn link_preserved_graph(&mut self) {
    let mut next = 0;
    while next < self.modules.modules.len() && !self.analysis_aborted() {
      let id = ModuleId::from_usize(next);
      next += 1;
      let first = self.modules.modules.len();
      for request in self.modules.modules[id].dynamic_requests().collect::<Vec<_>>() {
        if let Expression::StringLiteral(source) = request {
          self.resolve_import(id, source.value, true);
        } else if self.modules.opaque_candidates.is_empty() {
          self.modules.opaque_candidates =
            self.vfs.dynamic_import_candidates(&self.modules.modules[id].path, &[]);
        }
      }
      if first < self.modules.modules.len() {
        self.link_modules(first);
      }
    }
  }

  pub(crate) fn queue_dynamic_import(&mut self, name: Atom<'a>) {
    let first = self.modules.modules.len();
    let Some(id) = self.resolve_import(self.current_module, name, true) else { return };
    self.link_modules(first);
    self.mark_dynamic(id);
  }

  pub(crate) fn queue_dynamic_candidates(&mut self, quasis: &[&str]) {
    if self.modules.opaque_candidates.is_empty() {
      self.modules.opaque_candidates =
        self.vfs.dynamic_import_candidates(&self.module_info().path, quasis);
      // An unknown URL can also evaluate an already linked file again.
      // Copy candidates without instantiating unrelated modules here.
      self.modules.preserve_graph |= !self.modules.opaque_candidates.is_empty();
    }
  }

  fn mark_dynamic(&mut self, id: ModuleId) {
    let module = &mut self.modules.modules[id];
    if !module.dynamic {
      module.dynamic = true;
      self.modules.dynamic_imports.push_back(id);
      // A lone lazy root follows synchronous evaluation. A second root
      // or top-level await lets a writer race another module's reads.
      if self.modules.has_async_work {
        self.include(self.builtins.globals["globalThis"]);
      }
      self.modules.has_async_work = true;
    }
  }

  fn load_module(
    &mut self,
    path: String,
    lazy: bool,
    url_variant: Option<Atom<'a>>,
  ) -> Option<ModuleId> {
    if let Some(module_id) = self.modules.paths.get(path.as_str()) {
      // One output file can be evaluated as several independent modules.
      // Do not fold a write through one URL into a read through another.
      self.modules.preserve_graph |= self.modules.modules[*module_id].url_variant != url_variant;
      return Some(*module_id);
    }
    if self.modules.rejected_sources.contains_key(&path) || !self.analysis_step() {
      return None;
    }
    let source = self
      .vfs
      .read_file(&path)
      .map_err(|error| self.abort_analysis(format!("[{path}] {error}")))
      .ok()?;
    self.budget.add_source(source.len());
    let parsed =
      parse_source(self.allocator, &source, &path, self.config, self.modules.modules.is_empty())
        .and_then(|program| {
          let program = &*self.allocator.alloc(program);
          checked_semantic(&path, program).map(|semantic| (program, semantic))
        });
    let (program, semantic) = match parsed {
      Ok(module) => module,
      Err(_) if lazy => {
        // A parse error rejects only the requested promise. Keep the input
        // intact so the host reports the original error when it is loaded.
        self.modules.rejected_sources.insert(path, source);
        return None;
      }
      Err(error) => {
        self.abort_analysis(error);
        return None;
      }
    };
    let line_index = LineIndex::new(program.source_text);
    let module_id = ModuleId::from_usize(self.modules.modules.len());
    // A module has no lexical parent, including when import() is inside a function.
    let caller = self.replace_variable_scope(None);
    let variable_scope = self.push_variable_scope();
    self.variable_scope_mut().this = Some(if program.source_type.is_script() {
      self.builtins.globals["globalThis"]
    } else {
      self.factory.unknown
    });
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
      url_variant,
      line_index,
      program,
      long_chains: chains::long_chains(&semantic),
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
      async_observable: false,
      async_evaluation: false,
      lazy_root: None,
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
    let first = next;
    let mut suspending = Vec::new();
    let mut waiting = Vec::new();
    while next < self.modules.modules.len() && !self.analysis_aborted() {
      let id = ModuleId::from_usize(next);
      next += 1;
      let module = &mut self.modules.modules[id];
      // Only the initial link pass belongs to the synchronous entry graph.
      module.lazy_root = (first != 0).then_some(id);
      if has_top_level_await(&module.semantic) {
        self.modules.has_async_work = true;
        suspending.push(id);
        waiting.push(id);
      }
      let program = module.program;
      let mut seen = FxHashSet::default();
      for node in &program.body {
        let (source, clause) = match node {
          // A source import requests a host module source, not a JS evaluation.
          Statement::ImportDeclaration(node) if node.phase == Some(ImportPhase::Source) => continue,
          Statement::ImportDeclaration(node) => {
            self.modules.preserve_graph |= node.phase == Some(ImportPhase::Defer);
            (&node.source, &node.with_clause)
          }
          Statement::ExportAllDeclaration(node) => (&node.source, &node.with_clause),
          Statement::ExportNamedDeclaration(node) => {
            let Some(source) = &node.source else { continue };
            (source, &node.with_clause)
          }
          _ => continue,
        };
        // Check existence without populating the JavaScript resolution cache.
        // The same URL may also be imported without attributes.
        if has_attributes(clause.as_deref()) {
          if let Err(error) = self.vfs.resolve_module(&self.modules.modules[id].path, &source.value)
            && (first == 0 || !is_request_error(&error))
          {
            self.abort_analysis(error.to_string());
            return;
          }
          continue;
        }
        if let Some(target) = self.resolve_import(id, source.value, false)
          && seen.insert(target)
        {
          if self.modules.modules[target].async_evaluation {
            waiting.push(id);
          }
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
        analyzer.declare_hoisted_vars(
          program.scope_id.get().unwrap(),
          analyzer.module_info().variable_scope,
        );
      });
    }
    // Importers also wait for their transitive async dependencies. While
    // they wait, synchronous siblings can mutate other imports they read.
    if !waiting.is_empty() {
      let mut importers = FxHashMap::<ModuleId, Vec<ModuleId>>::default();
      for module in self.modules.modules.iter().skip(first) {
        for &dep in &module.dependencies {
          importers.entry(dep).or_default().push(module.id);
        }
      }
      while let Some(id) = waiting.pop() {
        let module = &mut self.modules.modules[id];
        if !module.async_evaluation {
          module.async_evaluation = true;
          if let Some(parents) = importers.get(&id) {
            waiting.extend(parents);
          }
        }
      }
    }
    // A sibling can run during suspension and observe writes to shared
    // dependencies. This applies to both static graphs and import() targets.
    while let Some(id) = suspending.pop() {
      let module = &mut self.modules.modules[id];
      if !module.async_observable {
        module.async_observable = true;
        suspending.extend(module.dependencies.iter().copied());
      }
    }
    if !self.analysis_aborted() {
      self.check_links(first);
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

  fn bind_script_globals(&mut self) {
    let module = self.current_module;
    let scope = self.module_info().variable_scope;
    let mut symbols = self.variable_scope().variables.keys().copied().collect::<Vec<_>>();
    symbols.sort_unstable();
    if let Some(global) = self.builtins.globals["globalThis"].as_object() {
      for symbol in symbols {
        let mut variable = self.variable_scope().variables[&symbol].borrow_mut();
        if variable.kind.is_redeclarable() {
          // A global var declaration does not reset an existing host property.
          if variable.value.is_none() {
            variable.value = Some(self.factory.computed_unknown(variable.decl_node));
          }
          drop(variable);
          let name = Atom::from_in(self.semantic().scoping().symbol_name(symbol), self.allocator);
          if matches!(name.as_str(), "undefined" | "Infinity" | "NaN") {
            // These globals reject writes even if redeclared with var.
            self.include_on_scope(scope, symbol);
            continue;
          }
          let key = self.factory.unmangable_string(name.as_str());
          // Resolve at read time. The result can be consumed after a later assignment.
          let read =
            self.factory.implemented_builtin_fn("script binding", move |analyzer, dep, _, _| {
              let value = analyzer
                .read_on_scope(module, scope, symbol)
                .flatten()
                .unwrap_or(analyzer.factory.unknown);
              analyzer.factory.computed(value, dep)
            });
          let getter = self.factory.computed(read, ScriptBinding(scope, symbol));
          global.init_property(self, PropertyKind::Get, key, getter, true);
        }
      }
    } else {
      // Other scripts can already hold callbacks that use these bindings.
      self.with_deferred_calls(|analyzer| {
        for symbol in symbols {
          analyzer.include_on_scope(scope, symbol);
        }
      });
    }
  }

  pub fn exec_module(&mut self, entry: ModuleId) {
    // A host can re-export this entry in a cycle, even when the entry
    // itself has no imports. Only hoisted functions are callable at link time.
    if self.modules.modules[entry].evaluation == Evaluation::Pending {
      self.with_deferred_calls(|analyzer| analyzer.register_exports(entry, true));
      self.call_exhaustive_callbacks();
    }

    // Depth first, in source order. An edge to an active module is a cycle,
    // not a second request to initialize that module.
    let mut stack = vec![(entry, false)];
    let mut first_suspension = true;
    while let Some((id, finish)) = stack.pop() {
      if self.analysis_aborted() {
        return;
      }
      let module = &mut self.modules.modules[id];
      if finish {
        if first_suspension && module.async_evaluation {
          first_suspension = false;
          // The stack holds both suspended ancestors and pending siblings.
          // Only siblings can run before the first suspended module resumes.
          if stack.iter().any(|&(_, finish)| !finish) {
            self.include(self.builtins.globals["globalThis"]);
          }
        }
        self.in_module(id, |analyzer, program| {
          // Declaration and evaluation use separate temporary control-flow frames.
          // Module locals belong to the active frame for the duration of evaluation.
          let current = analyzer.scoping.cf.current_id();
          for variable in analyzer.variable_scope().variables.values() {
            variable.borrow_mut().cf_scope = current;
          }
          if program.source_type.is_script() {
            analyzer.bind_script_globals();
          }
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
}

fn has_top_level_await(semantic: &Semantic<'_>) -> bool {
  let scopes = semantic.scoping();
  semantic.nodes().iter().any(|node| {
    let suspends = match node.kind() {
      AstKind::AwaitExpression(_) => true,
      AstKind::ForOfStatement(stmt) => stmt.r#await,
      AstKind::VariableDeclaration(decl) => decl.kind == VariableDeclarationKind::AwaitUsing,
      _ => false,
    };
    suspends
      && !scopes.scope_ancestors(node.scope_id()).any(|id| scopes.scope_flags(id).is_function())
  })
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
