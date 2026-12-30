use std::{
  mem,
  sync::atomic::{AtomicUsize, Ordering},
};

use rustc_hash::FxHashMap;

use crate::{
  Analyzer,
  dep::{CustomDepTrait, Dep, DepAtom},
  entity::Entity,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntityTrackerDep(usize);

static COUNTER: AtomicUsize = AtomicUsize::new(1);

impl<'a> CustomDepTrait<'a> for EntityTrackerDep {
  fn include(&self, analyzer: &mut Analyzer<'a>) {
    if let Some(entities) = analyzer.assoc_deps.to_entities.remove(self) {
      analyzer.include(entities);
    }
  }
}

#[derive(Debug)]
struct CallsiteValueDep<'a> {
  callsite: DepAtom,
  dep: Dep<'a>,
}

impl<'a> CustomDepTrait<'a> for CallsiteValueDep<'a> {
  fn include(&self, analyzer: &mut Analyzer<'a>) {
    analyzer.add_assoc_dep(self.callsite, self.dep);
  }
}

#[derive(Debug, Default)]
pub struct AssocDepMap<'a> {
  to_deps: FxHashMap<DepAtom, Vec<Dep<'a>>>,
  to_keys: FxHashMap<DepAtom, Vec<Entity<'a>>>,
  to_entities: FxHashMap<EntityTrackerDep, Vec<Entity<'a>>>,
}

impl<'a> AssocDepMap<'a> {
  pub fn alloc_entity_tracker(&mut self) -> EntityTrackerDep {
    let dep = EntityTrackerDep(COUNTER.fetch_add(1, Ordering::Relaxed));
    self.to_entities.insert(dep, vec![]);
    dep
  }
}

impl<'a> Analyzer<'a> {
  pub fn add_assoc_dep(&mut self, base: impl Into<DepAtom>, dep: Dep<'a>) {
    self.assoc_deps.to_deps.entry(base.into()).or_default().push(dep);
  }

  // A shared expression can be emitted because of another call. Retain its
  // input at this call only if the call itself survives tree shaking.
  pub fn add_callsite_value_dep(&mut self, site: impl Into<DepAtom>, value: Entity<'a>) {
    let callsite = self.call_scope().callsite.into();
    let dep = value.get_shallow_dep(self.factory);
    self.add_assoc_dep(site, self.dep(CallsiteValueDep { callsite, dep }));
  }

  pub fn add_callsite_dep(&mut self, dep: Dep<'a>) {
    self.add_assoc_dep(self.scoping.current_callsite, dep);
  }

  pub fn add_key_dep(&mut self, key: Entity<'a>) {
    self.assoc_deps.to_keys.entry(self.scoping.current_callsite.into()).or_default().push(key);
  }

  pub fn add_assoc_entity_dep(&mut self, base: EntityTrackerDep, entity: Entity<'a>) {
    if let Some(entities) = self.assoc_deps.to_entities.get_mut(&base) {
      entities.push(entity);
    } else {
      self.include(entity);
    }
  }

  pub fn post_analyze_handle_assoc_deps(&mut self) -> bool {
    let mut changed = false;

    let mut to_include = vec![];
    self.assoc_deps.to_deps.retain(|base, deps| {
      if self.included_atoms.is_included(*base) {
        to_include.push(mem::take(deps));
        changed = true;
        false
      } else {
        true
      }
    });
    self.include(to_include);

    let mut to_include = vec![];
    self.assoc_deps.to_keys.retain(|base, keys| {
      if self.included_atoms.is_included(*base) {
        to_include.push(mem::take(keys));
        changed = true;
        false
      } else {
        true
      }
    });
    for keys in to_include {
      for key in keys {
        key.include_mangable(self);
      }
    }

    changed
  }
}
