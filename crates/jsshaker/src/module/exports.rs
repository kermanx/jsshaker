use oxc::{
  ast::{
    AstKind,
    ast::{AssignmentOperator, BindingPattern, Expression},
  },
  semantic::SymbolId,
  span::Atom,
};
use rustc_hash::FxHashSet;

use super::{Evaluation, ExportedValue, ModuleId};
use crate::{
  Analyzer,
  dep::{Dep, DepAtom},
  entity::Entity,
  scope::variable_scope::EntityOrTDZ,
  value::TypeofResult,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Binding {
  Local(ModuleId, SymbolId),
  Default(ModuleId),
  Namespace(ModuleId),
  External,
  Missing,
  Ambiguous,
}

#[derive(Clone, Copy)]
pub(super) struct Link<'a> {
  binding: Binding,
  path: &'a [DepAtom],
}

impl<'a> Analyzer<'a> {
  // A suspended import can have an unknown current value while its binding
  // has a finite set of possible literal writes. Never fold the runtime read.
  pub(crate) fn dynamic_import_target_literals(&self, symbol: SymbolId) -> Option<Vec<Atom<'a>>> {
    let (module, symbol) = match self.module_info().imports.get(&symbol) {
      Some(ExportedValue::ReExport(id, name, _)) => match self.export_link(*id, *name).binding {
        Binding::Local(module, symbol) => (module, symbol),
        _ => return None,
      },
      Some(_) => return None,
      None => (self.current_module, symbol),
    };
    let semantic = &self.modules.modules[module].semantic;
    // Initializers of redeclared vars are writes too, but do not appear
    // in the symbol's reference list. Oxc includes the original declaration.
    let scope = semantic.scoping();
    let redeclarations = scope.symbol_redeclarations(symbol);
    let declarations = std::iter::once(scope.symbol_declaration(symbol))
      .chain(redeclarations.iter().skip(1).map(|r| r.declaration));
    let mut names = Vec::new();
    for id in declarations {
      let AstKind::VariableDeclarator(decl) = semantic.nodes().get_node(id).kind() else {
        return None;
      };
      let BindingPattern::BindingIdentifier(_) = &decl.id else { return None };
      if let Some(Expression::StringLiteral(init)) = &decl.init {
        names.push(init.value);
      } else if decl.init.is_some()
        || names.is_empty()
        // A bare redeclaration is a no-op, except in for-in and for-of heads.
        || matches!(
          semantic.nodes().parent_kind(semantic.nodes().parent_id(id)),
          AstKind::ForInStatement(_) | AstKind::ForOfStatement(_)
        )
      {
        return None;
      }
    }
    for reference in semantic.symbol_references(symbol).filter(|reference| reference.is_write()) {
      if let AstKind::AssignmentExpression(assignment) =
        semantic.nodes().parent_kind(reference.node_id())
        && assignment.operator == AssignmentOperator::Assign
        && let Expression::StringLiteral(literal) = &assignment.right
      {
        names.push(literal.value);
      } else {
        return None;
      }
    }
    Some(names)
  }

  // Resolve names without reading their values. A diamond is unambiguous
  // precisely when every path reaches the same binding.
  fn export_link(&self, id: ModuleId, name: Atom<'a>) -> Link<'a> {
    if let Some(link) = self.modules.links.borrow().get(&(id, name)) {
      return *link;
    }
    let mut pending = vec![(id, name)];
    let mut seen = FxHashSet::default();
    let mut binding = Binding::Missing;
    let mut path = self.factory.vec();
    let mut prefix = Vec::new();
    let mut branched = false;
    while let Some((id, name)) = pending.pop() {
      if !seen.insert((id, name)) {
        continue;
      }
      if !branched {
        prefix.push(((id, name), path.len()));
      }
      let module = &self.modules.modules[id];
      let Some(mut export) = module.named_exports.get(&name).copied() else {
        if name != "default" {
          if module.reexport_unknown {
            binding = Binding::External;
          }
          branched |= module.reexport_unknown || module.reexport_all.len() > 1;
          pending.extend(module.reexport_all.iter().map(|id| (*id, name)));
        }
        continue;
      };
      path.push(export.dep());
      if let ExportedValue::Variable(symbol, _) = export
        && let Some(import) = module.imports.get(&symbol)
      {
        export = *import;
        path.push(export.dep());
      }
      let target = match export {
        ExportedValue::Variable(symbol, _) => Binding::Local(id, symbol),
        ExportedValue::Value(..) => Binding::Default(id),
        ExportedValue::Namespace(source, _) => Binding::Namespace(source),
        ExportedValue::Unknown(_) => Binding::External,
        ExportedValue::ReExport(source, key, _) => {
          pending.push((source, key));
          continue;
        }
      };
      binding = match (binding, target) {
        (Binding::External, _) | (_, Binding::External) => Binding::External,
        (Binding::Missing, _) => target,
        (old, new) if old == new => old,
        _ => Binding::Ambiguous,
      };
    }
    // Straight re-export chains share a single flat allocation. Forks need
    // their own resolution because another branch can introduce ambiguity.
    let path = path.into_bump_slice();
    let mut links = self.modules.links.borrow_mut();
    for (key, start) in prefix {
      links.insert(key, Link { binding, path: &path[start..] });
    }
    Link { binding, path }
  }

  pub(super) fn check_links(&mut self, first: usize) {
    for i in first..self.modules.modules.len() {
      let module = &self.modules.modules[ModuleId::from_usize(i)];
      let requests = module
        .imports
        .values()
        .chain(module.named_exports.values())
        .filter_map(|v| {
          if let ExportedValue::ReExport(id, name, dep) = *v { Some((id, name, dep)) } else { None }
        })
        .collect::<Vec<_>>();
      for (id, name, dep) in requests {
        let link = self.export_link(id, name);
        // Linking can fail before any statement runs, even for an unused import.
        if matches!(link.binding, Binding::Missing | Binding::Ambiguous | Binding::External) {
          self.include((dep, link.path));
          if link.binding != Binding::Missing {
            self.add_assoc_dep(dep, self.dep(id));
          }
        }
      }
    }
  }

  fn read_link(&mut self, link: Link<'a>, escaping: bool) -> EntityOrTDZ<'a> {
    // Lazy roots and importers waiting for top-level await can observe
    // sibling writes in a different order. Only immutable primitives
    // retain their known values across this boundary.
    let deferred = !escaping
      && (self.module_info().async_evaluation
        || self.module_info().lazy_root.is_some_and(|root| match link.binding {
          Binding::Local(id, _) | Binding::Default(id) | Binding::Namespace(id) => {
            self.modules.modules[id].lazy_root != Some(root)
          }
          _ => false,
        }));
    let value = match link.binding {
      Binding::Local(id, symbol) => {
        let module = &self.modules.modules[id];
        let scope = module.variable_scope;
        if module.async_observable
          || ((escaping || deferred)
            && (module.evaluation != Evaluation::Evaluated || !self.is_readonly_symbol(id, symbol)))
        {
          self.include_on_scope(scope, symbol);
          // Widen a live value without initializing a lexical binding.
          self.scoping.variable.get(scope).variables[&symbol].borrow().value
        } else {
          self.read_on_scope(id, scope, symbol).unwrap()
        }
      }
      Binding::Default(id) => {
        let ExportedValue::Value(value, _) = self.modules.modules[id].named_exports["default"]
        else {
          unreachable!()
        };
        if self.modules.modules[id].async_observable {
          self.include((link.path, value));
          value.map(|_| self.factory.unknown)
        } else {
          if value.is_none() && !escaping {
            self.handle_tdz();
          }
          value
        }
      }
      Binding::Namespace(id) => Some(self.modules.modules[id].module_object),
      Binding::External if !escaping => None,
      Binding::External => Some(self.factory.unknown),
      Binding::Ambiguous | Binding::Missing => Some(self.factory.undefined),
    };
    if let Some(value) = value {
      if deferred && value.test_typeof().intersects(TypeofResult::Object | TypeofResult::Function) {
        Some(self.factory.computed_unknown((value, link.path)))
      } else {
        Some(self.factory.computed(value, link.path))
      }
    } else {
      // Even typeof and discarded reads can throw before initialization.
      if !escaping {
        self.global_effect();
      }
      self.include(link.path);
      None
    }
  }

  pub(crate) fn read_import(
    &mut self,
    import: ExportedValue<'a>,
    escaping: bool,
  ) -> EntityOrTDZ<'a> {
    let dep = import.dep();
    let link = match import {
      ExportedValue::ReExport(id, name, _) => self.export_link(id, name),
      ExportedValue::Unknown(_) => Link { binding: Binding::External, path: &[] },
      _ => unreachable!(),
    };
    if let Some(value) = self.read_link(link, escaping) {
      Some(self.factory.computed(value, dep))
    } else {
      self.include(dep);
      None
    }
  }

  pub fn get_export_value_by_name(
    &mut self,
    id: ModuleId,
    name: Atom<'a>,
    dep: Dep<'a>,
  ) -> Entity<'a> {
    let link = self.export_link(id, name);
    match link.binding {
      Binding::Ambiguous | Binding::Missing => self.factory.undefined,
      _ => self.read_link(link, false).unwrap_or_else(|| {
        if link.binding == Binding::External {
          self.include(id);
        }
        self.include(dep);
        self.factory.unknown
      }),
    }
  }

  // Deleting an own namespace key must still throw in the emitted graph.
  pub fn include_namespace_key(&mut self, id: ModuleId, name: Atom<'a>) -> Option<bool> {
    let link = self.export_link(id, name);
    match link.binding {
      Binding::Ambiguous | Binding::Missing => Some(false),
      Binding::External => None,
      _ => {
        let value = self.read_link(link, true);
        self.include(value);
        Some(true)
      }
    }
  }

  pub fn include_exports(&mut self, id: ModuleId) {
    // Exposing a namespace makes all its bindings observable at once. Do not
    // execute an exported function against a partially exposed namespace.
    self.with_deferred_calls(|analyzer| analyzer.register_exports(id, false));
  }

  pub(super) fn register_exports(&mut self, id: ModuleId, early: bool) {
    let mut visited = FxHashSet::default();
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
      let module = &mut self.modules.modules[id];
      if module.exports_included || (early && !visited.insert(id)) {
        continue;
      }
      // The final exposure must still observe initialized values and reassignments.
      module.exports_included = !early;
      pending.extend(module.reexport_all.iter().copied());
      let names = module.named_exports.keys().copied().collect::<Vec<_>>();
      let call_id = module.call_id;
      self.include(call_id);
      for name in names {
        let link = self.export_link(id, name);
        if let Binding::Namespace(source) = link.binding {
          self.include(link.path);
          pending.push(source);
        } else if early && let Binding::Local(source, symbol) = link.binding {
          // Use the value installed by declaration instantiation. Escaping the
          // binding itself here would widen every subsequent initialization.
          let scope = self.modules.modules[source].variable_scope;
          let value = self.scoping.variable.get(scope).variables[&symbol].borrow().value;
          self.include(value);
        } else {
          let value = self.read_link(link, true);
          self.include(value);
        }
      }
    }
  }

  pub fn get_exported_names(&self, id: ModuleId) -> Option<Vec<Atom<'a>>> {
    let mut seen = FxHashSet::default();
    let mut pending = vec![id];
    let mut keys = FxHashSet::default();
    while let Some(source) = pending.pop() {
      if !seen.insert(source) {
        continue;
      }
      let module = &self.modules.modules[source];
      if module.reexport_unknown {
        return None;
      }
      pending.extend(module.reexport_all.iter().copied());
      keys.extend(module.named_exports.keys().copied().filter(|k| source == id || k != "default"));
    }
    let mut keys = keys.into_iter().collect::<Vec<_>>();
    keys.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    keys.retain(|name| {
      !matches!(self.export_link(id, *name).binding, Binding::Ambiguous | Binding::Missing)
    });
    Some(keys)
  }
}
