use super::{ObjectPropertyValue, ObjectValue};
use crate::{
  analyzer::{Analyzer, rw_tracking::ReadWriteTarget},
  dep::{CustomDepTrait, Dep, DepCollector},
  entity::Entity,
  mangling::{MangleConstraint, ManglingDep},
  value::{ObjectProperty, escaped},
};

impl<'a> ObjectValue<'a> {
  // A summarized writer may run again without revisiting its body.
  // Deleting a field can reveal an inherited setter, and freezing it can
  // cause a previously ordinary assignment to throw.
  fn has_replayable_writes(&self) -> bool {
    self
      .keyed
      .borrow()
      .values()
      .any(|p| p.possible_values.iter().any(|v| matches!(v, ObjectPropertyValue::Consumed(..))))
  }

  pub fn note_possible_non_configurable(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) {
    if self.immutable || self.included.get() {
      return escaped::unknown_mutate(analyzer, dep);
    }

    let (target_depth, is_exhaustive, _, deps) = self.prepare_mutation(analyzer, dep);
    let dep = analyzer.dep((self.non_configurable_dep.get(), deps));
    self.non_configurable_dep.set(Some(dep));

    let target = ReadWriteTarget::ObjectAll(self.object_id());
    analyzer.track_write(target_depth, target);
    analyzer.request_exhaustive_callbacks(target);
    if is_exhaustive || self.has_replayable_writes() {
      self.include(analyzer);
    }
  }

  pub fn delete_property(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>, key: Entity<'a>) {
    if self.included.get() || self.immutable || self.non_configurable_dep.get().is_some() {
      self.include(analyzer);
      return escaped::delete_property(analyzer, dep, key);
    }

    let (target_depth, is_exhaustive, non_det, deps) = self.prepare_mutation(analyzer, dep);

    if is_exhaustive || self.has_replayable_writes() {
      self.include(analyzer);
      return escaped::delete_property(analyzer, dep, key);
    }

    let deps = analyzer.dep(deps);
    {
      let mut unknown_keyed = self.unknown.borrow_mut();
      if !unknown_keyed.possible_values.is_empty() {
        unknown_keyed.delete(true, analyzer.dep((deps, key)));
      }
    }

    if let Some(key_literals) = key.get_literals(analyzer) {
      let non_det = non_det || key_literals.len() > 1;
      let mangable = self.check_mangable(analyzer, &key_literals);
      let deps = if mangable { deps } else { analyzer.dep((deps, key)) };

      let mut keyed = self.keyed.borrow_mut();
      for &key_literal in &key_literals {
        let (key_str, key_atom) = key_literal.into();
        let target = ReadWriteTarget::ObjectField(self.object_id(), key_str);
        analyzer.track_write(target_depth, target);
        analyzer.request_exhaustive_callbacks(target);
        if let Some(property) = keyed.get_mut(&key_str) {
          property.delete(
            non_det,
            if mangable && let Some(key_atom) = key_atom {
              let prev_key = property.key.unwrap();
              let prev_atom = property.mangling.unwrap();
              analyzer.dep((
                deps,
                ManglingDep {
                  deps: (prev_key, key),
                  constraint: MangleConstraint::Eq(prev_atom, key_atom),
                },
              ))
            } else {
              deps
            },
          );
        } else if let Some(rest) = &self.rest {
          rest.borrow_mut().delete(true, analyzer.dep((deps, key)));
        } else {
          if mangable && let Some(key_atom) = key_atom {
            self.add_to_mangling_group(analyzer, key_atom);
          }
          keyed.insert(
            key_str,
            ObjectProperty {
              definite: false,
              enumerable: true,
              possible_values: analyzer.factory.vec(),
              non_existent: DepCollector::new(analyzer.factory.vec1(deps)),
              key: Some(key),
              mangling: if mangable { key_atom } else { None },
            },
          );
        }
      }
    } else {
      let target = ReadWriteTarget::ObjectAll(self.object_id());
      analyzer.track_write(target_depth, target);
      analyzer.request_exhaustive_callbacks(target);
      self.disable_mangling(analyzer);

      let deps = analyzer.dep((deps, key));

      let mut string_keyed = self.keyed.borrow_mut();
      for property in string_keyed.values_mut() {
        property.delete(true, deps);
      }
    }
  }
}
