use super::{ObjectProperty, ObjectPropertyValue, ObjectPrototype, ObjectValue};
use crate::{
  analyzer::{Analyzer, rw_tracking::ReadWriteTarget},
  dep::{Dep, DepCollector, DepVec},
  entity::Entity,
  mangling::MangleAtom,
  scope::CfScopeKind,
  utils::Found,
  value::{PropertyKeyValue, ValueTrait, escaped},
};

pub struct PendingSetter<'a> {
  pub non_det: bool,
  pub dep: Option<Dep<'a>>,
  pub setter: Entity<'a>,
}

impl<'a> ObjectValue<'a> {
  fn prototype_chain(&'a self) -> impl Iterator<Item = &'a Self> {
    std::iter::successors(Some(self), |object| match object.prototype.get() {
      ObjectPrototype::Custom(next) => Some(next),
      _ => None,
    })
  }

  pub(crate) fn may_have_setters(&'a self, analyzer: &mut Analyzer<'a>) -> bool {
    let has_setter = |property: &ObjectProperty<'a>| {
      property
        .possible_values
        .iter()
        .any(|v| matches!(v, ObjectPropertyValue::Property(_, Some(_))))
    };
    self.prototype_chain().any(|object| {
      object.prototype.get().may_have_unknown_accessors(analyzer)
        || matches!(object.prototype.get(), ObjectPrototype::Unknown(_))
        || has_setter(&object.unknown.borrow())
        || object.rest.as_ref().is_some_and(|rest| has_setter(&rest.borrow()))
        || object.keyed.borrow().values().any(has_setter)
    })
  }

  // An assignment rejected by an own or inherited descriptor can throw in
  // strict mode. In sloppy mode it must not create a shadowing data property.
  // An optional descriptor or deletion above a setter also affects which
  // object receives the write. Preserve that lookup instead of installing
  // a definite own field before the prototype chain has been consulted.
  fn needs_untracked_write(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    key: PropertyKeyValue<'a>,
  ) -> bool {
    let mut may_shadow = false;
    for object in self.prototype_chain() {
      if let Some(property) = object.keyed.borrow().get(&key) {
        // A shadowed __proto__ can invoke user code or store a data
        // property. Do not model that write as a prototype change.
        if key.is_proto() {
          return true;
        }
        if property.possible_values.iter().any(|v| {
          matches!(v, ObjectPropertyValue::Field(_, true) | ObjectPropertyValue::Property(_, None))
            || may_shadow && matches!(v, ObjectPropertyValue::Property(_, Some(_)))
        }) {
          return true;
        }
        if property.definite {
          return false;
        }
        may_shadow = true;
      }
      if object.prototype.get().may_have_unknown_accessors(analyzer) {
        return true;
      }
    }
    false
  }

  pub fn set_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
    value: Entity<'a>,
  ) {
    if self.global_namespace {
      self.include(analyzer);
    }
    if self.immutable {
      return escaped::set_property(analyzer, dep, key, value);
    }

    if self.included.get() {
      analyzer.track_escaped_write(ReadWriteTarget::ObjectAll(self.object_id()));
      return escaped::set_property(analyzer, dep, key, value);
    }

    let (target_depth, is_exhaustive, mut non_det, deps) = self.prepare_mutation(analyzer, dep);
    let key_literals = key.get_literals(analyzer);

    let untracked = match &key_literals {
      Some(keys) => keys.into_iter().any(|&k| self.needs_untracked_write(analyzer, k.into())),
      None => is_exhaustive || self.may_have_setters(analyzer),
    };
    if untracked || is_exhaustive && self.non_configurable_dep.get().is_some() {
      self.include(analyzer);
      return escaped::set_property(analyzer, dep, key, value);
    }

    let deps = analyzer.dep(deps);
    let value = analyzer.factory.computed(value, deps);
    let non_mangable_value = analyzer.factory.computed(value, key);

    let mut setters = vec![];
    let mut deferred_deps = vec![];

    if self.lookup_unknown_keyed_setters(analyzer, &mut setters).may_found() {
      non_det = true;
    }

    if let Some(key_literals) = key_literals {
      let mut keyed = self.keyed.borrow_mut();

      non_det |= key_literals.len() > 1;

      let mangable = self.check_mangable(analyzer, &key_literals);
      let value = if mangable { value } else { non_mangable_value };

      for &key_literal in &key_literals {
        let (key_str, key_atom) = key_literal.into();
        let value = if key_atom.is_none() { non_mangable_value } else { value };

        if key_str.is_proto() {
          drop(keyed);
          return self.set_prototype_from_value(analyzer, non_det, dep, key, value);
        }

        let target = ReadWriteTarget::ObjectField(self.object_id(), key_str);
        let exists = if let Some(property) = keyed.get_mut(&key_str) {
          if !property.definite && !property.enumerable {
            // Assignment after deletion creates an enumerable field. If deletion
            // was conditional, the old descriptor might still be in force.
            if !property.possible_values.is_empty() {
              drop(keyed);
              self.include(analyzer);
              return escaped::set_property(analyzer, dep, key, value);
            }
            property.enumerable = true;
          }
          let key = if property.definite { key } else { analyzer.factory.computed(key, deps) };
          if property.set(
            analyzer,
            is_exhaustive.then_some(target_depth),
            analyzer.symbol_registry.is_private_name(key_str),
            non_det,
            key,
            if mangable { key_atom } else { None },
            value,
            &mut setters,
            &mut deferred_deps,
          ) {
            analyzer.track_write(target_depth, target);
            analyzer.request_exhaustive_callbacks(target);
          }
          if property.definite {
            continue;
          }
          true
        } else {
          false
        };

        if let Some(rest) = &self.rest {
          if rest.borrow_mut().set(
            analyzer,
            None,
            false,
            true,
            key,
            None,
            value,
            &mut setters,
            &mut deferred_deps,
          ) {
            analyzer.track_write(target_depth, target);
            analyzer.request_exhaustive_callbacks(target);
          }
          continue;
        }

        let found =
          self.lookup_keyed_setters_on_proto(analyzer, key, key_str, key_atom, &mut setters);
        if exists || found.must_found() {
          continue;
        }

        analyzer.track_write(target_depth, target);
        analyzer.request_exhaustive_callbacks(target);
        if mangable && let Some(key_atom) = key_atom {
          self.add_to_mangling_group(analyzer, key_atom);
        }
        keyed.insert(
          key_str,
          ObjectProperty {
            definite: !non_det && found.must_not_found(),
            enumerable: !analyzer.symbol_registry.is_private_name(key_str),
            possible_values: analyzer.factory.vec1(if is_exhaustive {
              ObjectPropertyValue::new_included(
                analyzer,
                target_depth,
                analyzer.factory.vec1(value),
              )
            } else {
              ObjectPropertyValue::Field(value, false)
            }),
            non_existent: DepCollector::new(analyzer.factory.vec()),
            key: Some(analyzer.factory.computed(key, deps)),
            mangling: if mangable { key_atom } else { None },
          },
        );
      }
    } else {
      let target = ReadWriteTarget::ObjectAll(self.object_id());
      analyzer.track_write(target_depth, target);
      analyzer.request_exhaustive_callbacks(target);

      self.disable_mangling(analyzer);

      non_det = true;

      let mut unknown_keyed = self.unknown.borrow_mut();
      unknown_keyed.possible_values.push(ObjectPropertyValue::Field(non_mangable_value, false));

      let mut string_keyed = self.keyed.borrow_mut();
      for property in string_keyed.values_mut() {
        property.lookup_setters(analyzer, None, &mut setters);
      }

      if let Some(rest) = &self.rest {
        rest.borrow_mut().lookup_setters(analyzer, None, &mut setters);
      }

      self.lookup_any_string_keyed_setters_on_proto(analyzer, &mut setters);
    }

    if !setters.is_empty() {
      // Calling a setter depends on its lookup, but need not change the receiver.
      analyzer.track_read(self.cf_scope.0, ReadWriteTarget::ObjectAll(self.object_id()), None);
      let non_det = non_det || setters.len() > 1 || setters[0].non_det;
      // The lookup may require a previous prototype assignment.
      let mut deps = analyzer.factory.vec1(analyzer.dep((dep, key)));
      for owner in self.prototype_chain() {
        if let Some(dep) = owner.unknown.borrow_mut().non_existent.collect(analyzer.factory) {
          deps.push(dep);
        }
      }
      analyzer.push_cf_scope_with_deps(CfScopeKind::Dependent, deps, non_det);
      for s in setters {
        analyzer.cf_scope_mut().exited = if non_det { None } else { Some(false) };
        s.setter.call_as_setter(analyzer, s.dep, self.into(), non_mangable_value);
      }
      analyzer.pop_cf_scope();
    }

    analyzer.include(deferred_deps);
  }

  fn lookup_unknown_keyed_setters(
    &self,
    analyzer: &mut Analyzer<'a>,
    setters: &mut Vec<PendingSetter<'a>>,
  ) -> Found {
    let mut found = Found::False;

    found += self.unknown.borrow_mut().lookup_setters(analyzer, None, setters);

    match self.prototype.get() {
      ObjectPrototype::ImplicitOrNull => {}
      ObjectPrototype::Builtin(_) => {}
      ObjectPrototype::Custom(prototype) => {
        found += prototype.lookup_unknown_keyed_setters(analyzer, setters);
      }
      ObjectPrototype::Unknown(dep) => {
        setters.push(PendingSetter {
          non_det: true,
          dep: Some(dep),
          setter: analyzer.factory.computed_unknown(dep),
        });
        found = Found::Unknown;
      }
    }

    found
  }

  fn lookup_keyed_setters_on_proto(
    &self,
    analyzer: &mut Analyzer<'a>,
    key: Entity<'a>,
    key_str: PropertyKeyValue<'a>,
    mut key_atom: Option<MangleAtom>,
    setters: &mut Vec<PendingSetter<'a>>,
  ) -> Found {
    match self.prototype.get() {
      ObjectPrototype::ImplicitOrNull => Found::False,
      ObjectPrototype::Builtin(_) => Found::False, // FIXME: Setters on builtin prototypes
      ObjectPrototype::Custom(prototype) => {
        let found1 = if let Some(property) = prototype.keyed.borrow_mut().get_mut(&key_str) {
          if prototype.is_mangable() {
            if key_atom.is_none() {
              prototype.disable_mangling(analyzer);
            }
          } else {
            key_atom = None;
          }
          let mangling_dep = key_atom.map(|atom| property.make_mangling_dep(key, atom));
          let found = property.lookup_setters(analyzer, mangling_dep, setters);
          if property.definite {
            return found;
          }
          if found == Found::False { Found::False } else { Found::Unknown }
        } else {
          Found::False
        };

        let found2 =
          prototype.lookup_keyed_setters_on_proto(analyzer, key, key_str, key_atom, setters);

        found1 + found2
      }
      ObjectPrototype::Unknown(dep) => {
        setters.push(PendingSetter {
          non_det: false,
          dep: None,
          setter: analyzer.factory.computed_unknown((dep, key_atom)),
        });
        Found::Unknown
      }
    }
  }

  fn lookup_any_string_keyed_setters_on_proto(
    &self,
    analyzer: &mut Analyzer<'a>,
    setters: &mut Vec<PendingSetter<'a>>,
  ) {
    match self.prototype.get() {
      ObjectPrototype::ImplicitOrNull => {}
      ObjectPrototype::Builtin(_) => {}
      ObjectPrototype::Custom(prototype) => {
        if prototype.is_mangable() {
          prototype.disable_mangling(analyzer);
        }

        for property in prototype.keyed.borrow_mut().values_mut() {
          property.lookup_setters(analyzer, None, setters);
        }

        prototype.lookup_any_string_keyed_setters_on_proto(analyzer, setters);
      }
      ObjectPrototype::Unknown(_dep) => {}
    }
  }

  pub(super) fn prepare_mutation(
    &self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
  ) -> (usize, bool, bool, DepVec<'a>) {
    let target_depth = analyzer.find_first_different_cf_scope_for_object(self.cf_scope);

    let mut exhaustive = false;
    let mut non_det = false;
    let mut deps = analyzer.factory.vec1(dep);
    for depth in target_depth..analyzer.scoping.cf.stack_len() {
      let scope = analyzer.scoping.cf.data_at_mut(depth);
      exhaustive |= scope.is_exhaustive();
      non_det |= scope.non_det();
      if let Some(dep) = scope.deps.collect(analyzer.factory) {
        deps.push(dep);
      }
    }
    (target_depth, exhaustive, non_det, deps)
  }

  fn set_prototype_from_value(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    non_det: bool,
    dep: Dep<'a>,
    key: Entity<'a>,
    value: Entity<'a>,
  ) {
    let target = ReadWriteTarget::ObjectAll(self.object_id());
    let depth = analyzer.find_first_different_cf_scope_for_object(self.cf_scope);
    analyzer.track_write(depth, target);
    analyzer.request_exhaustive_callbacks(target);
    // An existing child can expose the change. Frozen targets and cyclic
    // links can throw, and the analysis graph must itself remain acyclic.
    if self.included_as_prototype.get()
      || self.non_configurable_dep.get().is_some()
      || value.as_object().is_some_and(|p| p.prototype_chain().any(|o| std::ptr::eq(o, self)))
    {
      self.include(analyzer);
      return escaped::set_property(analyzer, dep, key, value);
    }
    if analyzer.config.precise_dynamic_prototype {
      self.set_prototype(ObjectPrototype::Unknown(analyzer.factory.no_dep));
      return escaped::set_property(analyzer, dep, key, value);
    }

    let is_nullish = value.test_nullish();
    if non_det {
      let old_proto = match self.prototype.get() {
        ObjectPrototype::ImplicitOrNull => {
          if is_nullish == Some(true) {
            self.add_extra_dep(analyzer.dep((dep, key, value)));
            return;
          }
          None
        }
        ObjectPrototype::Builtin(_) => None,
        ObjectPrototype::Custom(prototype) => Some(analyzer.dep(prototype)),
        ObjectPrototype::Unknown(dep) => Some(dep),
      };
      self.set_prototype(ObjectPrototype::Unknown(analyzer.dep((old_proto, dep, key, value))));
    } else if is_nullish == Some(true) {
      self.set_prototype(ObjectPrototype::ImplicitOrNull);
      self.add_extra_dep(analyzer.dep((dep, key, value)));
    } else if let Some(object) = value.as_object() {
      self.set_prototype(ObjectPrototype::Custom(object));
      self.add_extra_dep(analyzer.dep((dep, key, value.get_shallow_dep(analyzer.factory))));
    } else {
      self.set_prototype(ObjectPrototype::Unknown(analyzer.dep((dep, key, value))));
    }
  }
}
