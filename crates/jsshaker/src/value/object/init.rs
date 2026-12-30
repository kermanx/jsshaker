use oxc::{allocator, ast::ast::PropertyKind};

use super::{ObjectProperty, ObjectPropertyValue, ObjectPrototype, ObjectValue};
use crate::{
  analyzer::{Analyzer, Factory, rw_tracking::ReadWriteTarget},
  dep::{Dep, DepCollector, DepTrait},
  entity::Entity,
  mangling::MangleConstraint,
  value::{PropertyKeyValue, TypeofResult},
};

impl<'a> ObjectValue<'a> {
  /// Define a new own property without invoking inherited
  /// setters. Defer redefinitions and observable descriptor reads to runtime.
  pub fn try_define_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
    fields: &ObjectValue<'a>,
  ) -> bool {
    let Some(literal) = key.get_literal(analyzer) else {
      return false;
    };
    let name = literal.into();
    if self.immutable
      || self.included_as_prototype.get()
      || self.keyed.borrow().contains_key(&name)
      || self.rest.is_some()
      || !self.unknown.borrow().possible_values.is_empty()
      || fields.included.get()
      || fields.rest.is_some()
      || !fields.unknown.borrow().possible_values.is_empty()
      || !matches!(
        fields.prototype.get(),
        ObjectPrototype::Builtin(_) | ObjectPrototype::ImplicitOrNull
      )
    {
      return false;
    }

    // ToPropertyDescriptor also reads non-enumerable fields.
    let (mut value, mut get, mut set) = (None, None, None);
    let mut configurable = false;
    let mut writable = None;
    let mut enumerable = false;
    for (key, property) in fields.keyed.borrow().iter() {
      let PropertyKeyValue::String(key) = key else { continue };
      let [ObjectPropertyValue::Field(field, _)] = property.possible_values.as_slice() else {
        return false;
      };
      if !property.definite {
        return false;
      }
      match key.as_str() {
        "value" => value = Some(*field),
        "get" if field.test_typeof() == TypeofResult::Function => get = Some(*field),
        "set" if field.test_typeof() == TypeofResult::Function => set = Some(*field),
        "get" | "set" => return false,
        "writable" => {
          let Some(flag) = field.test_truthy() else { return false };
          writable = Some(flag);
        }
        "configurable" => {
          let Some(flag) = field.test_truthy() else { return false };
          configurable = flag;
        }
        "enumerable" => {
          let Some(flag) = field.test_truthy() else { return false };
          enumerable = flag;
        }
        _ => {}
      }
    }
    if get.is_none() && set.is_none() {
      value.get_or_insert(analyzer.factory.undefined);
    } else if value.is_some() || writable.is_some() {
      return false;
    }

    let (depth, exhaustive, non_det, deps) = self.prepare_mutation(analyzer, dep);
    if exhaustive {
      return false;
    }
    analyzer.track_read(fields.cf_scope.0, ReadWriteTarget::ObjectAll(fields.object_id()), None);
    let dep = analyzer.dep(deps);
    let key = analyzer.factory.computed(key, dep);
    for (kind, field) in
      [(PropertyKind::Init, value), (PropertyKind::Get, get), (PropertyKind::Set, set)]
    {
      if let Some(field) = field {
        self.init_property(analyzer, kind, key, analyzer.factory.computed(field, dep), !non_det);
      }
    }
    {
      let mut keyed = self.keyed.borrow_mut();
      let property = keyed.get_mut(&name).unwrap();
      property.enumerable = enumerable;
      if let [ObjectPropertyValue::Field(_, readonly)] = property.possible_values.as_mut_slice() {
        *readonly = !writable.unwrap_or(false);
      }
    }
    let target = ReadWriteTarget::ObjectField(self.object_id(), name);
    analyzer.track_write(depth, target);
    analyzer.request_exhaustive_callbacks(target);
    if !configurable {
      self.note_possible_non_configurable(analyzer, dep);
    }
    true
  }

  pub fn try_init_instance_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
    value: Entity<'a>,
    kind: PropertyKind,
  ) -> bool {
    if self.immutable
      || self.included_as_prototype.get()
      || self.rest.is_some()
      || self.non_configurable_dep.get().is_some()
    {
      return false;
    }
    let (depth, exhaustive, non_det, deps) = self.prepare_mutation(analyzer, dep);
    if exhaustive {
      return false;
    }
    let literal = key.get_literal(analyzer);
    // Enumerability is a single flag. A conditional redefinition may
    // change it on just one path.
    if (non_det || literal.is_none()) && self.keyed.borrow().values().any(|p| !p.enumerable) {
      return false;
    }
    let target = match literal {
      Some(name) => ReadWriteTarget::ObjectField(self.object_id(), name.into()),
      None => ReadWriteTarget::ObjectAll(self.object_id()),
    };
    let dep = analyzer.dep(deps);
    let key = analyzer.factory.computed(key, dep);
    let value = analyzer.factory.computed(value, dep);
    self.init_property(analyzer, kind, key, value, !non_det);
    analyzer.track_write(depth, target);
    analyzer.request_exhaustive_callbacks(target);
    true
  }

  pub fn init_property(
    &self,
    analyzer: &mut Analyzer<'a>,
    kind: PropertyKind,
    key: Entity<'a>,
    value: Entity<'a>,
    definite: bool,
  ) {
    if let Some(key_literals) = key.get_literals(analyzer) {
      let mangable = self.check_mangable(analyzer, &key_literals);
      let value = if mangable { value } else { analyzer.factory.computed(value, key) };

      let definite = definite && key_literals.len() == 1;
      for &key_literal in &key_literals {
        let (key_str, key_atom) = key_literal.into();
        let value = if mangable && key_atom.is_none() {
          analyzer.factory.computed(value, key)
        } else {
          value
        };

        let mut keyed = self.keyed.borrow_mut();
        let existing = keyed.get_mut(&key_str);
        let reused_property = if definite {
          existing.as_ref().and_then(|existing| {
            for property in existing.possible_values.iter() {
              if let ObjectPropertyValue::Property(getter, setter) = property {
                return Some((*getter, *setter));
              }
            }
            None
          })
        } else {
          None
        };
        // A redefinition can disappear while both key expressions survive,
        // for example through a conditional key or a later write or delete.
        if mangable && let Some(key_atom) = key_atom {
          if let Some(existing) = &existing {
            analyzer.include(MangleConstraint::Eq(existing.mangling.unwrap(), key_atom));
          } else {
            self.add_to_mangling_group(analyzer, key_atom);
          }
        }
        let property_val = match kind {
          PropertyKind::Init => ObjectPropertyValue::Field(value, false),
          PropertyKind::Get => ObjectPropertyValue::Property(
            Some(value),
            reused_property.and_then(|(_, setter)| setter),
          ),
          PropertyKind::Set => ObjectPropertyValue::Property(
            reused_property.and_then(|(getter, _)| getter),
            Some(value),
          ),
        };
        if let Some(old) = existing {
          if !old.definite
            && let Some(previous) = old.key
          {
            // Either definition may establish insertion order at runtime.
            old.key =
              Some(analyzer.factory.computed(key, analyzer.factory.always_mangable_dep(previous)));
          }
          if definite {
            old.definite = true;
            old.enumerable = !analyzer.symbol_registry.is_private_name(key_str);
            old.possible_values.clear();
            old.non_existent.force_clear();
          }
          old.possible_values.push(property_val);
        } else {
          let property = ObjectProperty {
            definite,
            enumerable: !analyzer.symbol_registry.is_private_name(key_str),
            possible_values: analyzer.factory.vec1(property_val),
            non_existent: DepCollector::new(analyzer.factory.vec()),
            key: Some(key),
            mangling: if mangable { key_atom } else { None },
          };
          keyed.insert(key_str, property);
        }
      }
    } else {
      self.disable_mangling(analyzer);
      let value = analyzer.factory.computed(value, key);
      let property_val = match kind {
        PropertyKind::Init => ObjectPropertyValue::Field(value, false),
        PropertyKind::Get => ObjectPropertyValue::Property(Some(value), None),
        PropertyKind::Set => ObjectPropertyValue::Property(None, Some(value)),
      };
      self.unknown.borrow_mut().possible_values.push(property_val);
    }
  }

  pub fn init_spread(
    &self,
    analyzer: &mut Analyzer<'a>,
    dep: impl DepTrait<'a> + 'a,
    argument: Entity<'a>,
  ) {
    let enumerated = argument.enumerate_properties(analyzer, dep);
    for (definite, key, value) in enumerated.known.values().copied() {
      self.init_property(analyzer, PropertyKind::Init, key, value, definite);
    }
    let mut unknown = self.unknown.borrow_mut();
    if let Some(u) = enumerated.unknown {
      self.disable_mangling(analyzer);
      unknown.possible_values.push(ObjectPropertyValue::Field(u, false));
    }
    unknown.non_existent.push(enumerated.dep);
  }

  pub fn init_rest(&mut self, factory: &Factory<'a>, property: ObjectPropertyValue<'a>) {
    assert_eq!(self.mangling_group.get(), None);
    if let Some(rest) = &self.rest {
      rest.borrow_mut().possible_values.push(property);
    } else {
      self.rest = Some(allocator::Box::new_in(
        ObjectProperty {
          definite: false,
          enumerable: true,
          possible_values: factory.vec1(property),
          non_existent: DepCollector::new(factory.vec()),
          key: None,
          mangling: None,
        }
        .into(),
        factory.allocator,
      ));
    }
  }
}
