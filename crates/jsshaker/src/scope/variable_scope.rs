use std::{cell::RefCell, fmt};

use oxc::{
  allocator::{self, FromIn},
  ast::{AstKind, ast::Class},
  semantic::{ScopeId, SymbolId},
  span::Atom,
};

use super::cf_scope::CfScopeId;
use crate::{
  analyzer::{
    Analyzer,
    rw_tracking::{ReadWriteTarget, TrackReadCacheable},
  },
  ast::DeclarationKind,
  define_box_bump_idx,
  dep::{Dep, DepAtom, LazyDep},
  entity::Entity,
  module::{ExportedValue, ModuleId},
  utils::{ClassData, ast::AstKind2},
  value::ArgumentsValue,
};

define_box_bump_idx! {
  pub struct VariableScopeId for VariableScope<'static>;
}

pub type EntityOrTDZ<'a> = Option<Entity<'a>>; // None for TDZ

#[derive(Debug, Clone, Copy)]
pub struct Variable<'a> {
  pub kind: DeclarationKind,
  pub cf_scope: CfScopeId,
  pub exhausted: Option<LazyDep<'a, Dep<'a>>>,
  // The binding itself escapes or a callback can read or write it again.
  // Including its current value alone does not make future writes observable.
  pub exhausted_forever: bool,
  pub value: EntityOrTDZ<'a>,
  pub decl_node: AstKind2<'a>,
}

// The allocated target may differ from the receiver eventually bound by super().
pub struct DerivedConstructor<'a> {
  pub scope: VariableScopeId,
  pub cf_depth: usize,
  pub target: Entity<'a>,
  pub node: &'a Class<'a>,
  pub data: &'a RefCell<ClassData<'a>>,
}

pub struct VariableScope<'a> {
  pub variables: allocator::HashMap<'a, SymbolId, &'a RefCell<Variable<'a>>>,
  pub for_head_tdz: Option<DepAtom>,
  pub this: Option<Entity<'a>>,
  pub arguments: Option<(ArgumentsValue<'a>, allocator::Vec<'a, SymbolId>)>,
  pub super_class: Option<Entity<'a>>,
  pub static_super: bool,
  pub derived: Option<&'a DerivedConstructor<'a>>,
  pub private_names: Option<&'a allocator::HashMap<'a, &'a str, Entity<'a>>>,
}

impl fmt::Debug for VariableScope<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let mut map = f.debug_map();
    for (k, v) in self.variables.iter() {
      let v = v.borrow();
      map.entry(&k, &format!("{:?} {}", v.kind, v.value.is_some()));
    }
    map.finish()
  }
}

impl<'a> VariableScope<'a> {
  pub fn new_in(allocator: &'a allocator::Allocator) -> Self {
    VariableScope {
      variables: allocator::HashMap::new_in(allocator),
      for_head_tdz: None,
      this: None,
      arguments: None,
      super_class: None,
      static_super: false,
      derived: None,
      private_names: None,
    }
  }
}

impl<'a> Analyzer<'a> {
  fn variable(
    &self,
    scope: VariableScopeId,
    symbol: SymbolId,
  ) -> Option<&'a RefCell<Variable<'a>>> {
    self.scoping.variable.get(scope).variables.get(&symbol).copied()
  }

  // Initializer closures keep the original bindings. The first test uses
  // a copy; subsequent iterations are joined by the loop fixed point.
  pub(crate) fn enter_for_iteration(&mut self) {
    let initial = self.pop_variable_scope();
    let mut iteration = VariableScope::new_in(self.allocator);
    for (&symbol, cell) in &self.scoping.variable.get(initial).variables {
      let mut binding = *cell.borrow();
      if let Some(deps) = binding.exhausted {
        binding.exhausted = Some(self.factory.lazy_dep(self.factory.vec1(self.dep(deps))));
      }
      iteration.variables.insert(symbol, self.allocator.alloc(RefCell::new(binding)));
    }
    self.scoping.variable.push(iteration);
  }

  pub fn declare_hoisted_vars(&mut self, scope_id: ScopeId, scope: VariableScopeId) {
    // Hoisted var bindings exist before control flow reaches their declarations.
    let scoping = self.semantic().scoping();
    let declarations = scoping
      .iter_bindings_in(scope_id)
      .filter(|&symbol| {
        scoping.symbol_flags(symbol).is_function_scoped_declaration()
          && self.variable(scope, symbol).is_none()
      })
      .map(|symbol| scoping.symbol_declaration(symbol))
      .collect::<rustc_hash::FxHashSet<_>>();
    for declaration in declarations {
      if let AstKind::VariableDeclarator(declarator) =
        self.semantic().nodes().get_node(declaration).kind()
      {
        for binding in declarator.id.get_binding_identifiers() {
          let symbol = binding.symbol_id();
          if self.semantic().scoping().symbol_scope_id(symbol) == scope_id
            && self.variable(scope, symbol).is_none()
          {
            self.declare_binding_identifier(binding, None, DeclarationKind::Var);
          }
        }
      }
    }
  }

  fn declare_on_scope(
    &mut self,
    scope: VariableScopeId,
    kind: DeclarationKind,
    symbol: SymbolId,
    decl_node: AstKind2<'a>,
    fn_value: Option<Entity<'a>>,
  ) {
    if let Some(variable) = self.variable(scope, symbol) {
      // Here we can't use kind.is_untracked() because this time we are declaring a variable
      let old_kind = variable.borrow().kind;

      if old_kind.is_untracked() {
        self.include(decl_node);
        if let Some(val) = fn_value {
          val.include(self)
        }
        return;
      }

      if old_kind.is_shadowable() && kind.is_redeclarable() {
        // Redeclaration is sometimes allowed
        // var x = 1; var x = 2;
        // function f(x) { var x }
        let mut variable = variable.borrow_mut();
        variable.kind = kind;
        // FIXME: Not sure if this is correct - how to handle the first declaration?
        variable.decl_node = decl_node;
        drop(variable);
        if let Some(new_val) = fn_value {
          self.write_on_scope(scope, symbol, new_val);
        }
      } else {
        // Re-declaration
      }
    } else {
      let exhausted = fn_value.is_none()
        && self.scoping.variable.get(scope).for_head_tdz.is_none()
        && self.call_scope().exhausted_variables.contains(&symbol);

      let variable = self.allocator.alloc(RefCell::new(Variable {
        kind,
        cf_scope: if kind.is_var() {
          let depth = self.call_scope().cf_scope_depth;
          self.scoping.cf.depth_to_id(depth)
        } else {
          self.scoping.cf.current_id()
        },
        exhausted: exhausted
          .then(|| self.factory.lazy_dep(self.factory.vec1(self.dep((fn_value, decl_node))))),
        exhausted_forever: false,
        value: if exhausted && kind.is_var() { Some(self.factory.unknown) } else { fn_value },
        decl_node,
      }));
      self.scoping.variable.get_mut(scope).variables.insert(symbol, variable);
      if fn_value.is_some() {
        self.request_exhaustive_callbacks(ReadWriteTarget::Variable(scope, symbol));
      }
    }
  }

  fn init_on_scope(
    &mut self,
    scope: VariableScopeId,
    symbol: SymbolId,
    value: Option<Entity<'a>>,
    init_node: AstKind2<'a>,
  ) {
    let mut variable = self.variable(scope, symbol).unwrap().borrow_mut();
    if variable.kind.is_redeclarable() {
      if let Some(value) = value {
        drop(variable);
        // Only the declaration is hoisted. Its initializer assigns to
        // the closest binding, which may be a catch parameter.
        self.write_symbol(symbol, self.factory.computed(value, init_node));
      }
      return;
    }
    if let Some(deps) = variable.exhausted {
      variable.value = Some(self.factory.unknown);
      drop(variable);
      deps.push(self, self.dep((init_node, value)));
    } else {
      variable.value =
        Some(self.factory.computed(value.unwrap_or(self.factory.undefined), init_node));
      drop(variable);
    }
    self.resume_tdz_callbacks(ReadWriteTarget::Variable(scope, symbol));
  }

  /// None: not in this scope
  /// Some(None): in this scope, but TDZ
  /// Some(Some(val)): in this scope, and val is the value
  pub fn read_on_scope(
    &mut self,
    module: ModuleId,
    scope: VariableScopeId,
    symbol: SymbolId,
  ) -> Option<EntityOrTDZ<'a>> {
    let mut variable = self.variable(scope, symbol)?.borrow_mut();
    if variable.kind == DeclarationKind::Import
      && let Some(&import) = self.modules.modules[module].imports.get(&symbol)
    {
      drop(variable);
      return Some(self.read_import(import, false));
    }
    let decl_node = variable.decl_node;

    let value = variable.value.or_else(|| {
      variable.kind.is_var().then(|| self.factory.computed(self.factory.undefined, decl_node))
    });

    let cf_scope = variable.cf_scope;
    let value = if let Some(dep) = variable.exhausted {
      // A definite assignment may replace this lazy dependency even though
      // the variable's abstract value stays unknown.
      if !variable.exhausted_forever {
        variable.exhausted_forever =
          self.invalidate_fn_cache_since(self.find_first_different_cf_scope(cf_scope));
      }
      drop(variable);
      if let Some(value) = value {
        Some(self.factory.computed(value, dep))
      } else {
        self.track_read(cf_scope, ReadWriteTarget::Variable(scope, symbol), None);
        self.include(dep);
        None
      }
    } else {
      let may_change = if variable.value.is_none() {
        true
      } else if variable.kind.is_const() {
        false
      } else if variable.kind.is_var() {
        true
      } else {
        !self.is_readonly_symbol(module, symbol)
      };
      drop(variable);
      if may_change && value.is_some() && self.read_is_dynamic(cf_scope) {
        self.include_on_scope(scope, symbol);
        return Some(Some(self.factory.unknown));
      }
      let tracker_dep = self.track_read(
        cf_scope,
        ReadWriteTarget::Variable(scope, symbol),
        Some(if may_change {
          TrackReadCacheable::Mutable(value)
        } else {
          TrackReadCacheable::Immutable
        }),
      );
      if let (Some(value), Some(tracker_dep)) = (value, tracker_dep) {
        Some(self.factory.computed(value, tracker_dep))
      } else {
        value
      }
    };

    if value.is_none() {
      // TDZ
      self.include((decl_node, self.scoping.variable.get(scope).for_head_tdz));
      self.handle_tdz();
    }

    Some(value)
  }

  pub fn write_on_scope(
    &mut self,
    scope: VariableScopeId,
    symbol: SymbolId,
    new_val: Entity<'a>,
  ) -> bool {
    let Some(variable_cell) = self.variable(scope, symbol) else {
      return false;
    };
    let mut variable = variable_cell.borrow_mut();
    let kind = variable.kind;
    let decl_node = variable.decl_node;
    if let Some(tdz_dep) = self.scoping.variable.get(scope).for_head_tdz {
      drop(variable);
      self.include((decl_node, tdz_dep, new_val));
      self.handle_tdz();
    } else if kind.is_untracked() {
      drop(variable);
      self.include(new_val);
    } else if kind == DeclarationKind::Import {
      drop(variable);
      self.throw_builtin_error("Cannot assign to import binding");
      self.global_effect();
      self.include(decl_node);
      self.include(new_val);
      if let Some(&import) = self.module_info().imports.get(&symbol) {
        // Keep the imported export linked so the assignment can throw at runtime.
        let value = self.read_import(import, true);
        self.include(value);
      }
    } else if variable.value.is_none() && !kind.is_redeclarable() {
      drop(variable);
      // A writer also depends on initialization: it may succeed on a later call.
      self.read_on_scope(self.current_module, scope, symbol);
      self.include(new_val);
    } else if kind.is_const() {
      drop(variable);
      self.throw_builtin_error("Cannot assign to const variable");
      self.include(decl_node);
      new_val.include(self);
    } else {
      let target_cf_scope = self.find_first_different_cf_scope(variable.cf_scope);
      let (exec_dep, non_det) = self.get_exec_dep(target_cf_scope);

      if let Some(deps) = variable.exhausted {
        if !variable.exhausted_forever {
          variable.exhausted_forever = self.invalidate_fn_cache_since(target_cf_scope);
        }
        let dep = (exec_dep, decl_node, new_val);
        if !non_det && !variable.exhausted_forever {
          let deps = self.factory.lazy_dep(self.factory.vec1(self.dep(dep)));
          deps.track_writer(self, target_cf_scope, new_val);
          variable.exhausted = Some(deps);
          drop(variable);
          self.request_exhaustive_callbacks(ReadWriteTarget::Variable(scope, symbol));
        } else if deps.is_included() {
          drop(variable);
          self.include(dep);
        } else {
          deps.track_writer(self, target_cf_scope, new_val);
          deps.push(self, self.dep(dep));
        }
      } else {
        let old_val = variable.value;
        let mut exhaustive =
          self.track_write(target_cf_scope, ReadWriteTarget::Variable(scope, symbol));
        drop(variable);
        if self.request_exhaustive_callbacks(ReadWriteTarget::Variable(scope, symbol)) {
          // An early caller saw undefined. Replay it with the one definite
          // initializer without permanently losing the value after this write.
          let initializes_once = old_val.is_none()
            && !non_det
            && kind == DeclarationKind::Var
            && scope == self.module_info().variable_scope
            && self.module_info().program.source_type.is_module()
            && self.semantic().scoping().symbol_redeclarations(symbol).is_empty()
            && self.is_readonly_symbol(self.current_module, symbol);
          if !initializes_once {
            exhaustive = Some(true);
          }
        }

        let mut variable = variable_cell.borrow_mut();
        if let Some(exhaustive_forever) = exhaustive {
          if self.config.remember_exhausted_variables
            && target_cf_scope > self.call_scope().cf_scope_depth
          {
            self.call_scope_mut().exhausted_variables.insert(symbol);
          }
          let deps = self
            .factory
            .lazy_dep(self.factory.vec1(self.dep((exec_dep, decl_node, new_val, old_val))));
          deps.track_writer(self, target_cf_scope, new_val);
          variable.exhausted = Some(deps);
          variable.exhausted_forever = exhaustive_forever;
          variable.value = Some(self.factory.unknown);
        } else {
          variable.value = Some(self.factory.computed(
            if non_det {
              self.factory.union((old_val.unwrap_or(self.factory.undefined), new_val))
            } else {
              new_val
            },
            (exec_dep, decl_node),
          ));
        };
        drop(variable);
      }
    }
    true
  }

  pub fn include_on_scope(&mut self, scope: VariableScopeId, symbol: SymbolId) -> bool {
    if let Some(variable_cell) = self.variable(scope, symbol) {
      let mut variable = variable_cell.borrow_mut();
      variable.exhausted_forever = true;
      if let Some(dep) = variable.exhausted {
        drop(variable);
        self.include(dep);
      } else {
        let old_variable = *variable;
        variable.exhausted = Some(self.factory.included_lazy_dep);
        let initialized = variable.value.is_some() || variable.kind.is_var();
        if initialized {
          variable.value = Some(self.factory.unknown);
        }
        drop(variable);

        // Widening a live binding can invalidate a captured read just
        // like an assignment, even before any exported writer runs.
        let target = ReadWriteTarget::Variable(scope, symbol);
        self.track_write(self.find_first_different_cf_scope(old_variable.cf_scope), target);
        // Widening does not end the TDZ. Keep its waiters until initialization.
        if initialized {
          self.request_exhaustive_callbacks(target);
        }
        self.include(old_variable.decl_node);
        self.include(old_variable.value);
      }
      true
    } else {
      false
    }
  }

  fn mark_untracked_on_scope(&mut self, symbol: SymbolId) {
    let cf_scope_depth = self.call_scope().cf_scope_depth;
    let variable = self.allocator.alloc(RefCell::new(Variable {
      exhausted: Some(self.factory.included_lazy_dep),
      exhausted_forever: true,
      kind: DeclarationKind::UntrackedVar,
      cf_scope: self.scoping.cf.depth_to_id(cf_scope_depth),
      value: Some(self.factory.unknown),
      decl_node: AstKind2::ENVIRONMENT,
    }));
    let old = self.variable_scope_mut().variables.insert(symbol, variable);
    assert!(old.is_none());
  }

  pub fn include_arguments_on_scope(&mut self, scope: VariableScopeId) -> bool {
    if let Some((args_value, args_symbols)) = &mut self.scoping.variable.get_mut(scope).arguments {
      let args_value = *args_value;
      let args_symbols = args_symbols.drain(..).collect::<Vec<_>>();
      self.include(args_value);
      let mut arguments_included = true;
      for symbol in args_symbols {
        if !self.include_on_scope(scope, symbol) {
          // Still inside parameter declaration
          arguments_included = false;
        }
      }
      arguments_included
    } else {
      true
    }
  }
}

impl<'a> Analyzer<'a> {
  fn top_variable_scope(&self, kind: DeclarationKind) -> VariableScopeId {
    // println!("kind: {:?}", kind);
    if kind.is_var() {
      self.scoping.call.last().unwrap().body_variable_scope
    } else {
      self.scoping.variable.top().unwrap()
    }
  }

  pub fn declare_symbol(
    &mut self,
    symbol: SymbolId,
    decl_node: AstKind2<'a>,
    exporting: Option<DepAtom>,
    kind: DeclarationKind,
    fn_value: Option<Entity<'a>>,
  ) {
    let variable_scope = self.top_variable_scope(kind);
    self.declare_on_scope(variable_scope, kind, symbol, decl_node, fn_value);

    if let Some(exporting) = exporting {
      let name = Atom::from_in(self.semantic().scoping().symbol_name(symbol), self.allocator);
      // A later var can supply the live value without carrying the export.
      // Keep the original binding when this particular export is requested.
      let exporting =
        if kind.is_var() && !self.semantic().scoping().symbol_redeclarations(symbol).is_empty() {
          let link = DepAtom::from_counter();
          self.add_assoc_dep(link, self.dep((exporting, decl_node)));
          link
        } else {
          exporting
        };
      self.module_info_mut().named_exports.insert(name, ExportedValue::Variable(symbol, exporting));
    }

    if kind == DeclarationKind::FunctionParameter
      && let Some(arguments) = &mut self.variable_scope_mut().arguments
    {
      arguments.1.push(symbol);
    }
  }

  pub fn init_symbol(
    &mut self,
    symbol: SymbolId,
    value: Option<Entity<'a>>,
    kind: DeclarationKind,
    init_node: AstKind2<'a>,
  ) {
    let variable_scope = self.top_variable_scope(kind);
    self.init_on_scope(variable_scope, symbol, value, init_node);
  }

  /// `None` for TDZ
  pub fn read_symbol(&mut self, symbol: SymbolId) -> EntityOrTDZ<'a> {
    let mut scope = self.scoping.variable.top();
    while let Some(s) = scope {
      if let Some(value) = self.read_on_scope(self.current_module, s, symbol) {
        return value;
      }
      scope = self.scoping.variable.get_parent(s);
    }
    self.mark_unresolved_reference(symbol);
    Some(self.factory.unknown)
  }

  pub fn write_symbol(&mut self, symbol: SymbolId, new_val: Entity<'a>) {
    let mut scope = self.scoping.variable.top();
    while let Some(s) = scope {
      if self.write_on_scope(s, symbol, new_val) {
        return;
      }
      scope = self.scoping.variable.get_parent(s);
    }
    self.include(new_val);
    self.mark_unresolved_reference(symbol);
  }

  fn mark_unresolved_reference(&mut self, symbol: SymbolId) {
    if self.semantic().scoping().symbol_flags(symbol).is_function_scoped_declaration() {
      self.mark_untracked_on_scope(symbol);
    } else {
      self.throw_builtin_error("Unresolved identifier reference");
    }
  }

  pub fn handle_tdz(&mut self) {
    self.throw_builtin_error("Cannot access variable before initialization");
    self.global_effect();
  }

  pub fn get_this(&self) -> Entity<'a> {
    for scope in self.scoping.variable.iter_rev() {
      if let Some(this) = scope.this {
        return this;
      }
      if scope.derived.is_some() {
        return self.factory.unknown;
      }
    }
    unreachable!()
  }

  pub fn get_super_property_base(&mut self) -> Entity<'a> {
    for scope in self.scoping.variable.iter_rev() {
      if let Some(super_class) = scope.super_class {
        if scope.static_super {
          return if super_class.test_nullish() == Some(true) {
            self.factory.unknown
          } else {
            super_class
          };
        }
        return super_class.get_property(
          self,
          self.factory.no_dep,
          crate::builtin_string!("prototype"),
        );
      }
    }
    self.factory.unknown
  }
}
