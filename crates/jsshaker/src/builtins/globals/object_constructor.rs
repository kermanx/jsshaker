use std::borrow::BorrowMut;

use crate::{
  Analyzer, builtin_string,
  builtins::Builtins,
  dep::Dep,
  entity::{Entity, PropertyQuery},
  init_namespace, init_object,
  scope::CfScopeKind,
  value::{
    ArgumentsValue, ObjectPropertyValue, ObjectPrototype, PropertyKeyValue, TypeofResult,
    array::array_index, escaped,
  },
};

fn get_prototype_of<'a>(
  analyzer: &mut Analyzer<'a>,
  dep: Dep<'a>,
  this: Entity<'a>,
  args: ArgumentsValue<'a>,
) -> Entity<'a> {
  let value = args.get(analyzer, 0);
  if let Some(object) = value.as_object() {
    let prototype = object.exposed_prototype(analyzer);
    let result = analyzer.factory.pure_fn_returns_unknown.call(analyzer, dep, this, args);
    analyzer.factory.computed(result, prototype)
  } else {
    // A union may contain ordinary objects. An unknown receiver can also
    // be a proxy or a primitive that Reflect.getPrototypeOf rejects.
    let result = escaped::builtin_call(analyzer, dep, this, args);
    // Comparing two prototypes exposes neither object. Keep the possible
    // alias as a value so a write through the result still reaches it.
    analyzer.factory.union((result, analyzer.builtins.object_prototype.into()))
  }
}

impl<'a> Builtins<'a> {
  pub fn init_object_and_reflect(&mut self) {
    let factory = self.factory;

    let reflect = factory.global_namespace(ObjectPrototype::Builtin(&self.prototypes.object));
    reflect.init_rest(factory, ObjectPropertyValue::Field(factory.unknown, true));
    init_namespace!(reflect, factory, {
      "getPrototypeOf" => factory.implemented_builtin_fn("Reflect.getPrototypeOf", get_prototype_of),
    });
    self.globals.insert("Reflect", reflect.into());

    let statics = factory.builtin_object(ObjectPrototype::Builtin(&self.prototypes.function));
    statics.init_rest(factory, ObjectPropertyValue::Field(factory.unknown, true));

    init_object!(statics, factory, {
      "prototype" => factory.unknown_truthy,
      "assign" => self.create_object_assign_impl(),
      "keys" => self.create_object_keys_impl(),
      "values" => self.create_object_values_impl(),
      "entries" => self.create_object_entries_impl(),
      "freeze" => self.create_object_freeze_impl(),
      "defineProperty" => self.create_object_define_property_impl(),
      "create" => self.create_object_create_impl(),
      "is" => self.create_object_is_impl(),
      "setPrototypeOf" => self.create_object_set_prototype_of_impl(),
      "getPrototypeOf" => factory.implemented_builtin_fn("Object.getPrototypeOf", get_prototype_of),
      "defineProperties" => factory.implemented_builtin_fn("Object.defineProperties", escaped::builtin_call),
      "hasOwn" => self.create_object_has_own_impl(),
      "preventExtensions" => factory.implemented_builtin_fn("Object.preventExtensions", escaped::builtin_call),
      "seal" => factory.implemented_builtin_fn("Object.seal", escaped::builtin_call),
      "getOwnPropertyNames" => factory.implemented_builtin_fn("Object.getOwnPropertyNames", escaped::builtin_call),
      "getOwnPropertySymbols" => factory.implemented_builtin_fn("Object.getOwnPropertySymbols", escaped::builtin_call),
      "getOwnPropertyDescriptor" => factory.implemented_builtin_fn("Object.getOwnPropertyDescriptor", escaped::builtin_call),
      "isExtensible" => factory.pure_fn_returns_boolean,
      "isFrozen" => factory.pure_fn_returns_boolean,
      "isSealed" => factory.pure_fn_returns_boolean,
    });

    self.globals.borrow_mut().insert(
      "Object",
      self.factory.implemented_builtin_fn_with_statics("Object", escaped::builtin_call, statics),
    );
  }

  fn create_object_assign_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Object.assign", |analyzer, dep, this, args| {
      let target = args.get(analyzer, 0);

      // Assign interleaves each source read with a write. A setter could
      // observe the order or change the next source property.
      if target.as_object().is_none_or(|object| object.may_have_setters(analyzer)) {
        return escaped::builtin_call(analyzer, dep, this, args);
      }

      let mut deps = analyzer.factory.vec();
      let mut assign = |analyzer: &mut Analyzer<'a>, source: Entity<'a>, non_det: bool| {
        let enumerated = source.enumerate_properties(analyzer, dep);
        for (definite, key, value) in enumerated.known.into_values() {
          if !definite {
            analyzer.cf_scope_mut().exited = None;
          }
          target.set_property(analyzer, enumerated.dep, key, value);
          if !non_det {
            analyzer.cf_scope_mut().exited = Some(false);
          }
        }
        if let Some(unknown) = enumerated.unknown {
          target.set_property(analyzer, enumerated.dep, analyzer.factory.unknown_string, unknown);
        }
        deps.push(enumerated.dep);
      };

      analyzer.push_cf_scope(CfScopeKind::NonDet, false);
      for source in args.elements.iter().skip(1) {
        assign(analyzer, *source, false);
      }
      if let Some(rest) = args.rest {
        analyzer.cf_scope_mut().exited = None;
        assign(analyzer, rest, true);
      }
      analyzer.pop_cf_scope();

      analyzer.factory.computed(target, (dep, deps))
    })
  }

  fn create_object_keys_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Object.keys", |analyzer, dep, _, args| {
      let object = args.get(analyzer, 0);
      let array = analyzer.new_empty_array();
      object.observe_property_query(analyzer, dep, PropertyQuery::Own);
      if let Some(keys) = object.get_keys(analyzer, false) {
        for (_, key) in keys {
          if key.test_typeof().contains(TypeofResult::String) {
            array.init_rest(key);
          }
        }
      } else {
        array.init_rest(analyzer.factory.computed_unknown_string(object));
      }

      analyzer.factory.computed(array.into(), (dep, object.get_shallow_dep(analyzer.factory)))
    })
  }

  fn create_object_values_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Object.values", |analyzer, dep, _, args| {
      let object = args.get(analyzer, 0);
      object.observe_property_query(analyzer, dep, PropertyQuery::Own);
      let enumerated = object.enumerate_properties(analyzer, dep);

      let array = analyzer.new_empty_array();

      for (name, (_, key, value)) in enumerated.known {
        // Keep the original insertion slot across overwrites. Only index
        // keys need their spelling since they sort ahead of other strings.
        let PropertyKeyValue::String(name) = name else { continue };
        let slot = if array_index(name).is_some() {
          analyzer.dep(key)
        } else {
          analyzer.factory.always_mangable_dep(key)
        };
        array.init_rest(analyzer.factory.computed(value, slot));
      }

      if let Some(unknown) = enumerated.unknown {
        array.init_rest(unknown);
      }

      analyzer.factory.computed(array.into(), enumerated.dep)
    })
  }

  fn create_object_entries_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Object.entries", |analyzer, dep, _, args| {
      let object = args.get(analyzer, 0);
      object.observe_property_query(analyzer, dep, PropertyQuery::Own);
      let enumerated = object.enumerate_properties(analyzer, dep);

      let array = analyzer.new_empty_array();

      for (_, key, value) in enumerated.known.into_values() {
        let entry = analyzer.new_empty_array();
        entry.push_element(key.coerce_string(analyzer));
        entry.push_element(value);
        array.init_rest(entry.into());
      }

      if let Some(unknown) = enumerated.unknown {
        let entry = analyzer.new_empty_array();
        entry.push_element(analyzer.factory.unknown_string);
        entry.push_element(unknown);
        array.init_rest(entry.into());
      }

      analyzer.factory.computed(array.into(), enumerated.dep)
    })
  }

  fn create_object_freeze_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Object.freeze", |analyzer, dep, this, args| {
      let object = args.get(analyzer, 0);
      let dep = analyzer.dep((dep, object.get_shallow_dep(analyzer.factory)));
      if let Some(target) = object.as_object() {
        target.note_possible_non_configurable(analyzer, dep);
        if analyzer.config.preserve_property_attributes || object.value.may_call_proxy_trap(false) {
          object.unknown_mutate(analyzer, dep);
        }
      } else if object.test_nullish() != Some(true)
        && object.test_typeof().intersects(TypeofResult::Object | TypeofResult::Function)
      {
        escaped::builtin_call(analyzer, dep, this, args);
      }
      analyzer.factory.computed(object, dep)
    })
  }

  fn create_object_define_property_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Object.defineProperty", |analyzer, dep, this, args| {
      let object = args.get(analyzer, 0);
      let key = args.get(analyzer, 1).coerce_property_key(analyzer);
      let descriptor = args.get(analyzer, 2);

      // Descriptor getters and proxy traps can run even if the resulting object is unused.
      if !analyzer.config.preserve_property_attributes
        && let Some(target) = object.as_object()
        && let Some(fields) = descriptor.as_object()
        && target.try_define_property(
          analyzer,
          analyzer.dep((dep, object.get_shallow_dep(analyzer.factory), descriptor)),
          key,
          fields,
        )
      {
        let deps = analyzer.dep((dep, key, descriptor));
        analyzer.add_callsite_dep(deps);
        analyzer.factory.computed(object, deps)
      } else {
        escaped::builtin_call(analyzer, dep, this, args)
      }
    })
  }

  fn create_object_create_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Object.create", |analyzer, dep, this, args| {
      let proto = args.get(analyzer, 0);
      let properties = args.get(analyzer, 1);
      let valid = TypeofResult::Object | TypeofResult::Function;
      let types = proto.test_typeof();
      // Even an unused result must validate the prototype and read each
      // descriptor, including inherited getters on the descriptors themselves.
      if !types.intersects(valid)
        || (analyzer.config.preserve_exceptions && !valid.contains(types))
        || properties.test_is_undefined() != Some(true)
      {
        return escaped::builtin_call(analyzer, dep, this, args);
      }
      let (deps, prototype) = if proto.test_nullish() == Some(true) {
        (analyzer.dep((proto, dep)), ObjectPrototype::ImplicitOrNull)
      } else if let Some(proto_obj) = proto.as_object() {
        (
          analyzer.dep((proto.get_shallow_dep(analyzer.factory), dep)),
          ObjectPrototype::Custom(proto_obj),
        )
      } else {
        let deps = analyzer.dep((proto, dep));
        (deps, ObjectPrototype::Unknown(deps))
      };
      let mangling = analyzer.mangler.new_object_group();
      let object = analyzer.new_empty_object(prototype, Some(mangling));
      // Even a shallow use, such as a retained write, needs the prototype argument.
      analyzer.factory.computed(object.into(), deps)
    })
  }

  fn create_object_is_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Object.is", |analyzer, dep, _, args| {
      let lhs = args.get(analyzer, 0);
      let rhs = args.get(analyzer, 1);
      let (equality, mangle_constraint) = analyzer.op_strict_eq(lhs, rhs, true);

      if let Some(mangle_constraint) = mangle_constraint {
        self.factory.mangable(
          self.factory.computed(self.factory.boolean_maybe_unknown(equality), dep),
          (lhs, rhs),
          mangle_constraint,
        )
      } else {
        self.factory.computed(self.factory.boolean_maybe_unknown(equality), (dep, lhs, rhs))
      }
    })
  }

  fn create_object_has_own_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Object.hasOwn", |analyzer, dep, _, args| {
      let obj = args.get(analyzer, 0);
      let key = args.get(analyzer, 1).coerce_property_key(analyzer);
      obj.observe_property_query(analyzer, (dep, key), PropertyQuery::Own);
      let result = key.get_literal(analyzer).and_then(|lkey| {
        let (pkey, _) = lkey.into();
        obj.test_has_own(analyzer, pkey, false)
      });
      analyzer.factory.computed(analyzer.factory.boolean_maybe_unknown(result), (dep, obj, key))
    })
  }

  fn create_object_set_prototype_of_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Object.setPrototypeOf", |analyzer, dep, this, args| {
      let object = args.get(analyzer, 0);
      let proto = args.get(analyzer, 1);

      analyzer.add_callsite_dep(object.get_shallow_dep(analyzer.factory));
      analyzer.add_callsite_dep(proto.get_shallow_dep(analyzer.factory));

      if object.test_nullish() != Some(false)
        || proto.test_typeof().intersects(TypeofResult::_Primitive)
      {
        return escaped::builtin_call(analyzer, dep, this, args);
      }
      if let Some(object) = object.as_object() {
        // The same write can be conditional or observable through an escaped receiver.
        object.set_property(analyzer, dep, builtin_string!("__proto__"), proto);
      } else {
        object.unknown_mutate(analyzer, analyzer.factory.dep((dep, proto)));
      }

      analyzer.factory.computed(object, (dep, proto))
    })
  }
}
