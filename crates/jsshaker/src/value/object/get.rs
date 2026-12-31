use super::ObjectValue;
use crate::{
  analyzer::{
    Analyzer,
    rw_tracking::{ReadWriteTarget, TrackReadCacheable},
  },
  dep::{Dep, DepVec},
  entity::Entity,
  mangling::MangleAtom,
  scope::CfScopeKind,
  value::{LiteralValue, PropertyKeyValue, Value, escaped, object::ObjectPrototype},
};

pub(crate) struct GetPropertyContext<'a> {
  pub this: Value<'a>,
  pub key: Entity<'a>,
  pub values: Vec<Entity<'a>>,
  pub getters: Vec<Entity<'a>>,
  pub extra_deps: DepVec<'a>,
  pub mangable: bool,
}

impl<'a> ObjectValue<'a> {
  pub fn get_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    this: Value<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
  ) -> Entity<'a> {
    if analyzer.read_is_dynamic(self.cf_scope.0) {
      analyzer.include(self);
    }
    if self.included.get() {
      let result = escaped::get_property(self, analyzer, dep, key);
      // After a write to globalThis, a binding can still refer to the
      // original constructor and expose its prototype.
      if self.global_namespace
        && analyzer.builtins.globals["globalThis"]
          .as_object()
          .is_some_and(|o| std::ptr::eq(o, self))
        && let Some(LiteralValue::String(name, _)) = key.get_literal(analyzer)
        && (name.as_str() == "globalThis"
          || analyzer.builtins.tracked_prototype(name.as_str()).is_some())
      {
        return analyzer.factory.union((result, analyzer.builtins.globals[name.as_str()]));
      }
      return result;
    }

    let mut context = GetPropertyContext {
      this,
      key,
      values: vec![],
      getters: vec![],
      extra_deps: analyzer.factory.vec(),
      mangable: false,
    };
    let mut exhaustive_deps = (!self.immutable && !self.global_namespace).then(Vec::new);

    let mut check_rest = false;
    let key_literals = key.get_literals(analyzer);
    if let Some(key_literals) = &key_literals {
      context.mangable = self.check_mangable(analyzer, key_literals);
      for &key_literal in key_literals {
        let (key_str, key_atom) = key_literal.into();

        if !self.get_keyed(analyzer, &mut context, key_str, key_atom, exhaustive_deps.as_mut()) {
          check_rest = true;
        }
      }
    } else {
      self.disable_mangling(analyzer);
      self.get_any_keyed(analyzer, &mut context);
      check_rest = true;
      exhaustive_deps = None;
    }

    if check_rest {
      // Host globals may be accessors. A read alone does not expose the global object.
      if self.global_namespace && analyzer.config.unknown_property_read_side_effects {
        analyzer.include((dep, key));
        analyzer.global_effect();
      }
      if let Some(rest) = &self.rest {
        rest.borrow_mut().get_value(analyzer, &mut context);
        exhaustive_deps = None;
      } else {
        context.values.push(analyzer.factory.undefined);
      }
    }

    if self.get_unknown_keyed(analyzer, &mut context) {
      exhaustive_deps = None;
    }

    // Calling an inherited getter still depends on its lookup when the
    // returned value is discarded or folded to a constant.
    let lookup = analyzer.factory.dep_from_vec(context.extra_deps);
    if !context.getters.is_empty() {
      let non_det = check_rest || !context.values.is_empty() || context.getters.len() > 1;
      analyzer.push_cf_scope_with_deps(
        CfScopeKind::Dependent,
        analyzer.factory.vec1(if context.mangable { dep } else { analyzer.dep((dep, key)) }),
        non_det,
      );
      for getter in context.getters {
        analyzer.cf_scope_mut().exited = if non_det { None } else { Some(false) };
        context.values.push(getter.call_as_getter(analyzer, lookup, context.this.into()));
      }
      analyzer.pop_cf_scope();
    }

    if let Some(exhaustive_deps) = exhaustive_deps {
      for key in exhaustive_deps {
        analyzer.track_read(
          self.cf_scope.0,
          ReadWriteTarget::ObjectField(self.object_id(), key),
          None,
        );
      }
    } else if !self.immutable {
      let cacheable =
        self.global_namespace.then_some(TrackReadCacheable::InvalidatedBy(&self.included));
      analyzer.track_read(self.cf_scope.0, ReadWriteTarget::ObjectAll(self.object_id()), cacheable);
    }

    let value = analyzer.factory.try_union(context.values).unwrap_or(analyzer.factory.undefined);
    if context.mangable {
      // The key expression's dependencies are needed even without a matching own property.
      analyzer.factory.computed(value, (lookup, dep, key.get_shallow_dep(analyzer.factory)))
    } else {
      analyzer.factory.computed(value, (lookup, dep, key))
    }
  }

  fn get_keyed(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    context: &mut GetPropertyContext<'a>,
    key: PropertyKeyValue<'a>,
    mut key_atom: Option<MangleAtom>,
    exhaustive_deps: Option<&mut Vec<PropertyKeyValue<'a>>>,
  ) -> bool {
    if self.included.get() {
      let unknown = analyzer.factory.optional_computed(analyzer.factory.unknown, key_atom);
      if analyzer.config.unknown_property_read_side_effects {
        context.getters.push(unknown);
      } else {
        context.values.push(unknown);
      }
    }

    if !self.is_mangable() {
      key_atom = None;
    }

    let mut keyed = self.keyed.borrow_mut();
    if let Some(property) = keyed.get_mut(&key) {
      if let Some(exhaustive_deps) = exhaustive_deps
        && property.may_be_unincluded_field()
      {
        exhaustive_deps.push(key);
      }
      property.get(analyzer, context, key_atom);
      if property.definite {
        return true;
      }
    } else if let Some(exhaustive_deps) = exhaustive_deps {
      exhaustive_deps.push(key);
    }

    // An own property shadows the legacy accessor. Only include the
    // prototype when lookup can actually proceed past that property.
    if key.is_proto() {
      let proto = self.exposed_prototype(analyzer);
      context.values.push(analyzer.factory.computed_unknown((self, context.key, proto)));
    }
    if let Some(key_atom) = key_atom {
      self.add_to_mangling_group(analyzer, key_atom);
    }

    match self.prototype.get() {
      prototype if prototype.may_have_unknown_accessors(analyzer) => {
        context.getters.push(analyzer.factory.computed_unknown(context.key));
        false
      }
      ObjectPrototype::ImplicitOrNull => false,
      ObjectPrototype::Builtin(prototype) => {
        if let Some(value) = prototype.get_keyed(analyzer, key, context.this) {
          context.values.push(if let Some(key_atom) = key_atom {
            analyzer.factory.computed(value, key_atom)
          } else if context.mangable {
            analyzer.factory.computed(value, context.key)
          } else {
            value
          });
          true
        } else {
          false
        }
      }
      ObjectPrototype::Custom(prototype) => {
        prototype.get_keyed(analyzer, context, key, key_atom, None)
      }
      ObjectPrototype::Unknown(dep) => {
        let unknown = analyzer.factory.computed_unknown((dep, context.key));
        if analyzer.config.unknown_property_read_side_effects {
          context.getters.push(unknown);
        } else {
          context.values.push(unknown);
        }
        false
      }
    }
  }

  pub(crate) fn exposed_prototype(&self, analyzer: &Analyzer<'a>) -> Option<&'a ObjectValue<'a>> {
    match self.prototype.get() {
      ObjectPrototype::Builtin(proto)
        if std::ptr::eq(proto, &analyzer.builtins.prototypes.object) =>
      {
        Some(analyzer.builtins.object_prototype)
      }
      ObjectPrototype::Builtin(proto)
        if std::ptr::eq(proto, &analyzer.builtins.prototypes.function) =>
      {
        Some(if std::ptr::eq(self, analyzer.builtins.function_prototype) {
          analyzer.builtins.object_prototype
        } else {
          analyzer.builtins.function_prototype
        })
      }
      ObjectPrototype::Custom(proto) => Some(proto),
      _ => None,
    }
  }

  fn get_any_keyed(&self, analyzer: &mut Analyzer<'a>, context: &mut GetPropertyContext<'a>) {
    for property in self.keyed.borrow_mut().values_mut() {
      property.get(analyzer, context, None);
    }
    match self.prototype.get() {
      ObjectPrototype::ImplicitOrNull => {}
      prototype if prototype.may_have_unknown_accessors(analyzer) => {
        context.getters.push(analyzer.factory.computed_unknown(context.key));
      }
      ObjectPrototype::Builtin(_) => {}
      ObjectPrototype::Custom(prototype) => prototype.get_any_keyed(analyzer, context),
      ObjectPrototype::Unknown(_dep) => {}
    }
  }

  fn get_unknown_keyed(
    &self,
    analyzer: &Analyzer<'a>,
    context: &mut GetPropertyContext<'a>,
  ) -> bool {
    let mut unknown_keyed = self.unknown.borrow_mut();
    unknown_keyed.get_value(analyzer, context);
    (match self.prototype.get() {
      ObjectPrototype::ImplicitOrNull => false,
      ObjectPrototype::Builtin(_) => false,
      ObjectPrototype::Custom(prototype) => prototype.get_unknown_keyed(analyzer, context),
      ObjectPrototype::Unknown(dep) => {
        context.values.push(analyzer.factory.computed_unknown(dep));
        true
      }
    }) || !unknown_keyed.possible_values.is_empty()
  }
}
