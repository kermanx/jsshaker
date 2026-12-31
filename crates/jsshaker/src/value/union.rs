use std::{array, cell::Cell, fmt::Debug, iter::Copied, slice};

use oxc::allocator::{self, Allocator};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
  AbstractIterator, ArgumentsValue, EnumeratedProperties, LiteralValue, ObjectPrototype,
  PropertyKeyValue, TypeofResult, ValueTrait,
  cacheable::{Cacheable, UnionKey},
};
use crate::{
  analyzer::{Analyzer, Factory},
  dep::Dep,
  entity::Entity,
  mangling::MangleAtom,
  use_included_flag,
  utils::skip_hash_eq::SkipHashEq,
  value::{ObjectId, ObjectValue, literal::PossibleLiterals},
};

#[derive(Debug)]
pub struct UnionValue<'a, V: UnionValues<'a> + Debug + 'a> {
  /// Possible values
  values: V,
  included: Cell<bool>,
  phantom: std::marker::PhantomData<&'a ()>,
}

impl<'a, V: UnionValues<'a> + Debug + 'a> ValueTrait<'a> for UnionValue<'a, V> {
  fn include(&'a self, analyzer: &mut Analyzer<'a>) {
    use_included_flag!(self);

    analyzer.with_deferred_calls(|analyzer| {
      for value in self.values.iter() {
        value.include(analyzer);
      }
    });
  }

  fn include_mangable(&'a self, analyzer: &mut Analyzer<'a>) -> bool {
    if !self.included.get() {
      let mut included = true;
      analyzer.with_deferred_calls(|analyzer| {
        for value in self.values.iter() {
          included &= value.include_mangable(analyzer);
        }
        self.included.set(included);
      });
      included
    } else {
      true
    }
  }

  fn unknown_mutate(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) {
    for value in self.values.iter() {
      value.unknown_mutate(analyzer, dep);
    }
  }

  fn get_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
  ) -> Entity<'a> {
    self.dispatch(analyzer, |analyzer, v| v.get_property(analyzer, dep, key))
  }

  fn set_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
    value: Entity<'a>,
  ) {
    self.dispatch_each(analyzer, |analyzer, v| v.set_property(analyzer, dep, key, value));
  }

  fn enumerate_properties(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
  ) -> EnumeratedProperties<'a> {
    let mut total = 0usize;
    let mut known = FxHashMap::<PropertyKeyValue<'a>, (usize, Entity<'a>, Entity<'a>)>::default();
    let mut unknown = analyzer.factory.vec();
    let mut deps = analyzer.factory.vec();
    for entity in self.values.iter() {
      total += 1;
      let enumerated = entity.enumerate_properties(analyzer, dep);
      for (key, (definite, key_v, value)) in enumerated.known {
        let present = usize::from(definite);
        known
          .entry(key)
          .and_modify(|(count, key_vs, values)| {
            *count += present;
            *key_vs = analyzer.factory.union((*key_vs, key_v));
            *values = analyzer.factory.union((*values, value));
          })
          .or_insert((present, key_v, value));
      }
      if let Some(unknown_value) = enumerated.unknown {
        unknown.push(unknown_value);
      }
      deps.push(enumerated.dep);
    }
    EnumeratedProperties {
      known: known
        .into_iter()
        .map(move |(key, (count, key_v, value))| (key, (total == count, key_v, value)))
        .collect(),
      unknown: analyzer.factory.try_union(unknown),
      dep: analyzer.dep(deps),
    }
  }

  fn delete_property(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>, key: Entity<'a>) {
    analyzer.exec_non_det(|analyzer| {
      for entity in self.values.iter() {
        analyzer.cf_scope_mut().reset_non_det();
        entity.delete_property(analyzer, dep, key);
      }
    })
  }

  fn call(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    self.dispatch(analyzer, |analyzer, v| v.call(analyzer, dep, this, args))
  }

  fn construct(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    self.dispatch(analyzer, |analyzer, v| v.construct(analyzer, dep, args))
  }

  fn jsx(&'a self, analyzer: &mut Analyzer<'a>, props: Entity<'a>) -> Entity<'a> {
    self.dispatch(analyzer, |analyzer, v| v.jsx(analyzer, props))
  }

  fn r#await(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) -> Entity<'a> {
    let values = analyzer.exec_non_det(|analyzer| {
      self.values.map(analyzer.allocator, |v| {
        analyzer.cf_scope_mut().reset_non_det();
        v.r#await(analyzer, dep)
      })
    });
    analyzer.factory.union(values)
  }

  fn may_call_custom_iterator(&'a self) -> bool {
    self.values.iter().any(|v| v.value.may_call_custom_iterator())
  }

  fn iterate(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) -> AbstractIterator<'a> {
    let mut elements = Vec::new();
    let mut prefix_len = usize::MAX;
    let mut rest = analyzer.factory.vec();
    let mut deps = analyzer.factory.vec();
    let mut arrays = Vec::new();

    analyzer.push_non_det_cf_scope();
    for entity in self.values.iter() {
      analyzer.cf_scope_mut().reset_non_det();
      let (e, r, d, arr) = entity.iterate(analyzer, dep);
      // Only positions present in every alternative are guaranteed steps.
      // Padding a shorter iterator would move later spreads and arguments.
      prefix_len = prefix_len.min(e.len());
      if elements.len() < prefix_len {
        elements.resize_with(prefix_len, || analyzer.factory.vec());
      }
      for (i, el) in e[..prefix_len].iter().copied().enumerate() {
        elements[i].push(el);
      }
      rest.extend(e.into_iter().skip(prefix_len).chain(r));
      deps.push(d);
      arrays.extend(arr);
    }
    if elements.len() > prefix_len {
      for e in elements.drain(prefix_len..) {
        rest.extend(e);
      }
    }
    analyzer.pop_cf_scope();

    (
      elements.into_iter().map(|e| analyzer.factory.union(e)).collect(),
      analyzer.factory.try_union(rest),
      analyzer.factory.dep(deps),
      arrays,
    )
  }

  fn identity_dep(&'a self, factory: &Factory<'a>) -> Option<Dep<'a>> {
    let mut deps = factory.vec();
    for entity in self.values.iter() {
      deps.push(entity.identity_dep(factory));
    }
    Some(factory.dep(deps))
  }

  fn get_shallow_dep(&'a self, factory: &Factory<'a>) -> Option<Dep<'a>> {
    let mut deps = factory.vec();
    for entity in self.values.iter() {
      deps.push(entity.get_shallow_dep(factory));
    }
    if deps.is_empty() { None } else { Some(factory.dep(deps)) }
  }

  fn coerce_string(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    // TODO: dedupe
    let values = self.values.map(analyzer.allocator, |v| v.coerce_string(analyzer));
    analyzer.factory.union(values)
  }

  fn coerce_number(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    // TODO: dedupe
    let values = self.values.map(analyzer.allocator, |v| v.coerce_number(analyzer));
    analyzer.factory.union(values)
  }

  fn coerce_primitive(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    let values = self.values.map(analyzer.allocator, |v| v.coerce_primitive(analyzer));
    analyzer.factory.union(values)
  }

  fn coerce_property_key(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    let values = self.values.map(analyzer.allocator, |v| v.coerce_property_key(analyzer));
    analyzer.factory.union(values)
  }

  fn coerce_jsx_child(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    let values = self.values.map(analyzer.allocator, |v| v.coerce_jsx_child(analyzer));
    analyzer.factory.union(values)
  }

  fn get_literals(&'a self, analyzer: &Analyzer<'a>) -> Option<PossibleLiterals<'a>> {
    let mut result = FxHashSet::default();
    for entity in self.values.iter() {
      result.extend(entity.get_literals(analyzer)?.into_iter());
    }
    Some(if result.len() == 1 {
      PossibleLiterals::Single(result.into_iter().next().unwrap())
    } else {
      PossibleLiterals::Multiple(result.into_iter().collect())
    })
  }

  fn get_literal(&'a self, analyzer: &Analyzer<'a>) -> Option<LiteralValue<'a>> {
    let mut iter = self.values.iter();
    let result = iter.next()?.get_literal(analyzer)?;
    for entity in iter {
      let lit = entity.get_literal(analyzer)?;
      if lit != result {
        return None;
      }
    }
    Some(result)
  }

  fn may_call_proxy_trap(&'a self, check_proto: bool) -> bool {
    self.values.iter().any(|v| v.value.may_call_proxy_trap(check_proto))
  }

  fn track_shape_read(&'a self, analyzer: &mut Analyzer<'a>, key: Option<PropertyKeyValue<'a>>) {
    for entity in self.values.iter() {
      entity.value.track_shape_read(analyzer, key);
    }
  }

  fn get_keys(
    &'a self,
    analyzer: &Analyzer<'a>,
    check_proto: bool,
  ) -> Option<Vec<(bool, Entity<'a>)>> {
    let mut result = Vec::new();
    for entity in self.values.iter() {
      let keys = entity.value.get_keys(analyzer, check_proto)?;
      result.extend(keys.into_iter().map(|(_, key)| (false, key)));
    }
    Some(result)
  }

  fn get_constructor_prototype(
    &'a self,
    _analyzer: &mut Analyzer<'a>,
    _dep: Dep<'a>,
  ) -> Option<(Dep<'a>, ObjectPrototype<'a>, ObjectPrototype<'a>)> {
    // TODO: Support this
    None
  }
  fn as_object(&'a self) -> Option<&'a ObjectValue<'a>> {
    // TODO: Support this
    None
  }

  fn test_typeof(&self) -> TypeofResult {
    let mut result = TypeofResult::_None;
    for entity in self.values.iter() {
      result |= entity.test_typeof();
    }
    result
  }

  fn test_truthy(&self) -> Option<bool> {
    let mut iter = self.values.iter();
    let result = iter.next().unwrap().test_truthy()?;
    for entity in iter {
      if entity.test_truthy()? != result {
        return None;
      }
    }
    Some(result)
  }

  fn has_nullish_alternative(&self) -> bool {
    self.values.iter().any(|v| v.value.has_nullish_alternative())
  }

  fn test_nullish(&self) -> Option<bool> {
    let mut iter = self.values.iter();
    let result = iter.next().unwrap().test_nullish()?;
    for entity in iter {
      if entity.test_nullish()? != result {
        return None;
      }
    }
    Some(result)
  }

  fn test_has_own(&self, key: PropertyKeyValue<'a>, check_proto: bool) -> Option<bool> {
    let mut iter = self.values.iter();
    let result = iter.next().unwrap().value.test_has_own(key, check_proto)?;
    for entity in iter {
      if entity.value.test_has_own(key, check_proto)? != result {
        return None;
      }
    }
    Some(result)
  }

  // Cached calls can reuse the same set of alternatives while selecting
  // different members at runtime. Pointer equality cannot decide ===.
  fn is_shared_value(&self) -> bool {
    true
  }

  fn as_cacheable(&self, factory: &Factory<'a>) -> Option<Cacheable<'a>> {
    self.key(factory, |v| v.as_cacheable(factory))
  }

  fn as_union_key(&self, factory: &Factory<'a>) -> Option<Cacheable<'a>> {
    self.key(factory, |v| v.value.as_union_key(factory))
  }
}

impl<'a, V: UnionValues<'a> + Debug> UnionValue<'a, V> {
  fn dispatch(
    &self,
    analyzer: &mut Analyzer<'a>,
    run: impl Fn(&mut Analyzer<'a>, Entity<'a>) -> Entity<'a>,
  ) -> Entity<'a> {
    // Replays may append more results. Only the merged values need to live in the arena.
    let mut results = Vec::with_capacity(self.values.len());
    self.dispatch_each(analyzer, |analyzer, value| results.push(run(analyzer, value)));
    if analyzer.analysis_aborted() {
      analyzer.factory.unknown
    } else {
      analyzer.factory.try_union(results).unwrap()
    }
  }

  fn dispatch_each(
    &self,
    analyzer: &mut Analyzer<'a>,
    mut run: impl FnMut(&mut Analyzer<'a>, Entity<'a>),
  ) {
    use crate::{analyzer::rw_tracking::BranchAccesses, scope::CfScopeKind};

    let mut run_arm = |analyzer: &mut Analyzer<'a>, value, replay| {
      let parent = analyzer.dispatch_arm.replace((analyzer.scoping.call.len(), replay));
      run(analyzer, value);
      analyzer.dispatch_arm = parent;
    };
    let mut combined = BranchAccesses::default();
    let mut conflict = false;
    for value in self.values.iter() {
      if !analyzer.analysis_step() {
        return;
      }
      analyzer.push_cf_scope(CfScopeKind::Dispatch(BranchAccesses::default()), true);
      run_arm(analyzer, value, false);
      let CfScopeKind::Dispatch(accesses) = analyzer.pop_cf_scope().kind else { unreachable!() };
      conflict |= combined.merge(accesses);
    }
    // The alternatives have no execution order. If an arm could see a
    // sibling's writes, revisit them with the same widening used for loops.
    if conflict {
      analyzer.run_to_stability("union", true, false, |analyzer| {
        for value in self.values.iter() {
          if !analyzer.analysis_step() {
            break;
          }
          analyzer.cf_scope_mut().reset_non_det();
          run_arm(analyzer, value, true);
        }
        analyzer.factory.never
      });
    }
  }

  fn key(
    &self,
    factory: &Factory<'a>,
    project: impl Fn(Entity<'a>) -> Option<Cacheable<'a>>,
  ) -> Option<Cacheable<'a>> {
    let mut result = allocator::Vec::with_capacity_in(self.values.len(), factory.allocator);
    for value in self.values.iter() {
      result.push((project(value)?, SkipHashEq(value)));
    }
    Some(Cacheable::Union(UnionKey(result.into_bump_slice())))
  }
}

pub trait UnionValues<'a> {
  fn len(&self) -> usize;
  type Iter<'b>: ExactSizeIterator<Item = Entity<'a>>
  where
    Self: 'b,
    'a: 'b;
  fn iter<'b>(&'b self) -> Self::Iter<'b>
  where
    'a: 'b;
  fn map(&self, allocator: &'a Allocator, f: impl FnMut(Entity<'a>) -> Entity<'a>) -> Self;
}

impl<'a> UnionValues<'a> for allocator::Vec<'a, Entity<'a>> {
  fn len(&self) -> usize {
    self.iter().len()
  }
  type Iter<'b>
    = Copied<slice::Iter<'b, Entity<'a>>>
  where
    Self: 'b,
    'a: 'b;
  fn iter<'b>(&'b self) -> Self::Iter<'b>
  where
    'a: 'b,
  {
    self.as_slice().iter().copied()
  }
  fn map(&self, allocator: &'a Allocator, f: impl FnMut(Entity<'a>) -> Entity<'a>) -> Self {
    allocator::Vec::from_iter_in(self.iter().map(f), allocator)
  }
}

impl<'a> UnionValues<'a> for (Entity<'a>, Entity<'a>) {
  fn len(&self) -> usize {
    2
  }
  type Iter<'b>
    = array::IntoIter<Entity<'a>, 2>
  where
    Self: 'b,
    'a: 'b;
  fn iter<'b>(&'b self) -> Self::Iter<'b>
  where
    'a: 'b,
  {
    [self.0, self.1].into_iter()
  }
  fn map(&self, _allocator: &'a Allocator, mut f: impl FnMut(Entity<'a>) -> Entity<'a>) -> Self {
    (f(self.0), f(self.1))
  }
}

#[derive(Default)]
pub struct UnionMerger<'a> {
  unknown: Option<Entity<'a>>,
  objects: FxHashMap<ObjectId, Entity<'a>>,
  strings: Vec<Entity<'a>>,
  string_indices: FxHashMap<(&'a str, Option<MangleAtom>), usize>,
  others: FxHashMap<Cacheable<'a>, Entity<'a>>,
}

impl<'a> UnionMerger<'a> {
  fn add(&mut self, cacheable: Cacheable<'a>, value: Entity<'a>, factory: &Factory<'a>) {
    match cacheable {
      Cacheable::Never => {}
      Cacheable::Unknown => {
        self.unknown = Some(if let Some(old) = self.unknown {
          factory.computed(old, value)
        } else {
          value.get_actual_value(factory)
        });
      }
      Cacheable::Union(UnionKey(values)) => {
        // TODO: This is bad: dep shared
        let dep = value.get_shallow_dep(factory);
        for &(c, v) in values {
          self.add(c, factory.computed(v.0, dep), factory);
        }
      }
      Cacheable::Object(object_id) | Cacheable::Array(object_id) => {
        self
          .objects
          .entry(object_id)
          .and_modify(|v| *v = factory.computed(*v, value.get_shallow_dep(factory)))
          .or_insert(value);
      }
      Cacheable::String(text, SkipHashEq(atom)) => {
        // Keep encounter order and both sources. Including the whole duplicate as a
        // dependency would also pin its atom when only a mangled key is needed.
        let index = *self.string_indices.entry((text, atom)).or_insert(self.strings.len());
        if let Some(old) = self.strings.get_mut(index) {
          *old = factory.computed(*old, value.get_shallow_dep(factory));
        } else {
          self.strings.push(value);
        }
      }
      _ => {
        self
          .others
          .entry(cacheable)
          .and_modify(|v| *v = factory.computed(*v, value))
          .or_insert(value.get_actual_value(factory));
      }
    };
  }

  pub fn merge(factory: &Factory<'a>, values: impl Iterator<Item = Entity<'a>>) -> Entity<'a> {
    let mut merger = Self::default();

    let mut results = factory.vec();

    for value in values {
      if let Some(key) = value.value.as_union_key(factory) {
        merger.add(key, value, factory);
      } else {
        results.push(value);
      }
    }

    results.extend(merger.strings);
    results.extend(merger.others.values().copied());

    if let Some(unknown) = merger.unknown {
      // A union with an unknown global can still point to the original
      // constructor. Keep its mutable prototype reachable through aliases.
      if merger.objects.is_empty()
        && !merger
          .others
          .keys()
          .any(|key| matches!(key, Cacheable::BuiltinFn("Object" | "Array" | "Function")))
      {
        return if results.is_empty() { unknown } else { factory.computed(unknown, results) };
      } else {
        results.push(unknown);
      }
    }

    results.extend(merger.objects.into_values());

    match results.len() {
      0 => factory.never,
      1 => results[0],
      2 => factory
        .alloc(UnionValue {
          values: (results[0], results[1]),
          included: Cell::new(false),
          phantom: std::marker::PhantomData,
        })
        .into(),
      _ => factory
        .alloc(UnionValue {
          values: results,
          included: Cell::new(false),
          phantom: std::marker::PhantomData,
        })
        .into(),
    }
  }
}

#[cfg(test)]
mod tests {
  use insta::assert_snapshot;
  use oxc::allocator::Allocator;

  use crate::{
    Analyzer, TreeShakeConfig,
    dep::DepAtom,
    entity::Entity,
    mangling::AtomState,
    value::{
      ObjectPrototype,
      cacheable::{Cacheable, UnionKey},
    },
    vfs::SingleFileFs,
  };

  fn test_analyzer(allocator: &Allocator) -> Analyzer<'_> {
    let config =
      allocator.alloc(TreeShakeConfig { advanced: true, ..TreeShakeConfig::recommended() });
    Analyzer::new_in(Box::new(SingleFileFs(String::new())), config, allocator)
  }

  #[test]
  fn joining_aliases_is_independent_of_order_and_grouping() {
    let allocator = Allocator::default();
    let config = TreeShakeConfig::recommended();
    let mut analyzer = Analyzer::new_in(Box::new(SingleFileFs(String::new())), &config, &allocator);
    let f = analyzer.factory;
    let a: Entity<'_> = analyzer.new_empty_object(ObjectPrototype::ImplicitOrNull, None).into();
    let b: Entity<'_> = analyzer.new_empty_array().into();
    let c: Entity<'_> = analyzer.new_empty_object(ObjectPrototype::ImplicitOrNull, None).into();
    let d: Entity<'_> = analyzer.new_empty_array().into();
    let mut report = String::new();
    for values in [[a, b, c, a], [d, c, b, b]] {
      let sources = [(); 4].map(|_| DepAtom::from_counter());
      let [x, y, z, alias] = std::array::from_fn(|i| f.computed(values[i], sources[i]));
      let left = f.union((f.union((x, y)), f.union((z, alias))));
      let right = f.union((z, f.union((alias, f.union((y, x))))));
      assert_eq!(left.as_cacheable(f), right.as_cacheable(f));
      let Some(Cacheable::Union(UnionKey(entries))) = right.as_cacheable(f) else { unreachable!() };
      let mut names = Vec::new();
      for &(key, _) in entries {
        let index =
          [a, b, c, d].iter().position(|v| v.as_cacheable(f).as_ref() == Some(&key)).unwrap();
        names.push(['a', 'b', 'c', 'd'][index]);
      }
      names.sort_unstable();
      report.extend(names);
      analyzer.include(right.get_shallow_dep(f));
      let included = sources.iter().filter(|s| analyzer.is_included(**s)).count();
      report.push_str(&format!(", {included} sources\n"));
    }
    assert_snapshot!(report, @"abc, 4 sources
bcd, 4 sources");
  }

  #[test]
  fn string_joins_preserve_dependencies_and_key_identity() {
    let allocator = Allocator::default();
    let mut analyzer = test_analyzer(&allocator);
    let factory = analyzer.factory;
    let atom = analyzer.mangler.new_atom("property");
    let mut key = factory.mangable_string("property", atom);
    let mut sources = Vec::new();

    for _ in 0..8 {
      let left = DepAtom::from_counter();
      let right = DepAtom::from_counter();
      sources.extend([left, right]);
      key = factory.union((factory.computed(key, left), factory.computed(key, right)));
    }

    let key_was_pinned = key.include_mangable(&mut analyzer);
    assert!(matches!(analyzer.mangler.states[atom], AtomState::Constrained(..)));
    let sources_included = sources.into_iter().all(|source| analyzer.is_included(source));
    let a = factory.mangable_string("property", analyzer.mangler.new_atom("property"));
    let b = factory.mangable_string("property", analyzer.mangler.new_atom("property"));
    let plain = factory.unmangable_string("property");
    let other = factory.unmangable_string("other");
    let other_atom = factory.mangable_string("other", analyzer.mangler.new_atom("other"));
    let keys = |x, y, z| factory.union((factory.union((x, y)), z)).as_cacheable(factory);
    let original = keys(a, b, other);
    let reordered = original == keys(other, a, b);
    let redistributed = original == keys(other, other_atom, a);

    let distinct_keys = factory.union((factory.union((a, b)), plain));
    let distinct_count = match distinct_keys.as_cacheable(factory) {
      Some(Cacheable::Union(UnionKey(values))) => values.len(),
      _ => 1,
    };

    assert_snapshot!(
      format!("sources included: {sources_included}\nkey pinned: {key_was_pinned}\ndistinct keys: {distinct_count}\nsame cache key after reorder: {reordered}, after redistribution: {redistributed}"),
      @"sources included: true
key pinned: false
distinct keys: 3
same cache key after reorder: true, after redistribution: false"
    );
  }

  #[test]
  fn jsx_joins_only_same_identity() {
    let allocator = Allocator::default();
    let mut analyzer = test_analyzer(&allocator);
    let factory = analyzer.factory;
    let element = factory.react_element(factory.unknown, factory.unknown);
    let other = factory.react_element(factory.unknown, factory.unknown);
    let mut report = String::new();
    for values in [[element, other, element], [element, element, other]] {
      let sources = [(); 3].map(|_| DepAtom::from_counter());
      let [a, b, c] = std::array::from_fn(|i| factory.computed(values[i], sources[i]));
      let left = factory.union((factory.union((a, b)), c));
      let right = factory.union((c, factory.union((b, a))));
      assert!(right.as_cacheable(factory).is_none());
      let key = right.value.as_union_key(factory);
      assert_eq!(key, left.value.as_union_key(factory));
      let Some(Cacheable::Union(UnionKey(entries))) = key else { unreachable!() };
      analyzer.include(right.get_shallow_dep(factory));
      let included = sources.into_iter().filter(|s| analyzer.is_included(*s)).count();
      report.push_str(&format!("{} identities, {included} sources\n", entries.len()));
    }
    assert_snapshot!(report, @"2 identities, 3 sources
2 identities, 3 sources");
  }
}
