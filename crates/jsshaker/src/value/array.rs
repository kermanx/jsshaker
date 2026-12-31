use std::cell::{Cell, RefCell};

use oxc::allocator;
use rustc_hash::FxHashMap;

use super::{
  AbstractIterator, ArgumentsValue, EnumeratedProperties, LiteralValue, ObjectId, PropertyKeyValue,
  TypeofResult, ValueTrait, cacheable::Cacheable, escaped,
};
use crate::{
  analyzer::{Analyzer, Factory, rw_tracking::ReadWriteTarget},
  dep::{Dep, DepCollector, DepVec},
  entity::Entity,
  scope::CfScopeVer,
  utils::{parse_canonical_index, snapshot_vec::SnapshotVec, version::Version},
  value::{literal::string::ToAtomRef, object::ObjectPrototype},
};

pub(crate) const MAX_TRACKED_ARRAY_LENGTH: usize = 1024;

pub(crate) fn array_index(key: &str) -> Option<usize> {
  parse_canonical_index(key).filter(|&index| index < u32::MAX as usize)
}

#[derive(Debug)]
pub struct ArrayValue<'a> {
  id: ObjectId,
  pub included: Cell<bool>,
  pub version: Version,
  pub deps: RefCell<DepCollector<'a>>,
  pub cf_scope: CfScopeVer,
  pub elements: RefCell<SnapshotVec<'a, Option<Entity<'a>>>>,
  pub rest: RefCell<SnapshotVec<'a, Entity<'a>>>,
}

impl<'a> ValueTrait<'a> for ArrayValue<'a> {
  fn include(&'a self, analyzer: &mut Analyzer<'a>) {
    if self.included.replace(true) {
      analyzer.track_escaped_write(ReadWriteTarget::Array(self.id));
      return;
    }

    self.version.untrack();
    analyzer.with_deferred_calls(|analyzer| {
      self.deps.borrow().include_all(analyzer);
      self.elements.borrow().include(analyzer);
      self.rest.borrow().include(analyzer);
    });

    let target_depth = analyzer.find_first_different_cf_scope(self.cf_scope.0);
    analyzer.track_write(target_depth, ReadWriteTarget::Array(self.id));
    analyzer.request_exhaustive_callbacks(ReadWriteTarget::Array(self.id));
  }

  fn unknown_mutate(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) {
    if self.included.get() {
      analyzer.track_escaped_write(ReadWriteTarget::Array(self.id));
      return escaped::unknown_mutate(analyzer, dep);
    }

    let (is_exhaustive, _, exec_deps) = self.prepare_mutation(analyzer, dep);

    if is_exhaustive {
      self.include(analyzer);
      return escaped::unknown_mutate(analyzer, dep);
    }

    self.version.untrack();
    self.deps.borrow_mut().push(analyzer.dep((exec_deps, dep)));
  }

  fn get_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
  ) -> Entity<'a> {
    if analyzer.read_is_dynamic(self.cf_scope.0) {
      self.include(analyzer);
    }
    if self.may_hit_inherited_accessor(analyzer, key) {
      analyzer.include((self, dep, key));
      analyzer.global_effect();
      return analyzer.factory.unknown;
    }
    if self.included.get() {
      return escaped::get_property(self, analyzer, dep, key);
    }

    analyzer.track_read(self.cf_scope.0, ReadWriteTarget::Array(self.id), None);

    if !self.version.trackable() {
      return analyzer.factory.computed_unknown((self, dep, key));
    }

    let dep = analyzer.dep((dep, key, self.deps(analyzer)));
    if let Some(key_literals) = key.get_literals(analyzer) {
      let mut result = allocator::Vec::with_capacity_in(key_literals.len(), analyzer.allocator);
      let mut rest_added = false;
      for &key_literal in &key_literals {
        match key_literal {
          LiteralValue::String(key, _) => {
            if let Some(index) = array_index(key) {
              if let Some(element) = self.elements.borrow().get(index) {
                result.push(element.unwrap_or(analyzer.factory.undefined));
              } else if !rest_added {
                rest_added = true;
                result.extend(self.rest.borrow().iter().copied());
                result.push(analyzer.factory.undefined);
              }
            } else if key == "length" {
              result.push(self.get_length().map_or_else(
                || analyzer.factory.computed_unknown_number(self.rest.borrow_mut().snapshot()),
                |length| analyzer.factory.number(length as f64),
              ));
            } else if let Some(property) = analyzer.builtins.prototypes.array.get_keyed(
              analyzer,
              PropertyKeyValue::String(key),
              self,
            ) {
              result.push(property);
            } else {
              result.push(analyzer.factory.unmatched_prototype_property);
            }
          }
          LiteralValue::Symbol(key) => {
            if let Some(property) = analyzer.builtins.prototypes.array.get_keyed(
              analyzer,
              PropertyKeyValue::Symbol(key),
              self,
            ) {
              result.push(property);
            } else {
              result.push(analyzer.factory.unmatched_prototype_property);
            }
          }
          _ => unreachable!("Invalid property key"),
        }
      }
      analyzer.factory.computed_union(result, dep)
    } else {
      analyzer.factory.computed_unknown((
        self.elements.borrow_mut().snapshot(),
        self.rest.borrow_mut().snapshot(),
        dep,
      ))
    }
  }

  fn set_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
    value: Entity<'a>,
  ) {
    if self.included.get() || self.may_hit_inherited_accessor(analyzer, key) {
      self.include(analyzer);
      return escaped::set_property(analyzer, dep, key, value);
    }

    let (is_exhaustive, non_det, exec_deps) = self.prepare_mutation(analyzer, dep);

    if is_exhaustive {
      self.include(analyzer);
      return escaped::set_property(analyzer, dep, key, value);
    }

    let deps = analyzer.dep((exec_deps, key));
    'known: {
      let Some(key_literals) = key.get_literals(analyzer) else {
        break 'known;
      };

      let trackable = self.version.increment();
      let definite = !non_det && key_literals.len() == 1;
      for &key_literal in &key_literals {
        match key_literal {
          LiteralValue::String(key_str, _) => {
            if let Some(index) = array_index(key_str) {
              if !trackable {
                break 'known;
              }
              let value = analyzer.factory.computed(value, deps);
              let mut elements = self.elements.borrow_mut();
              if let Some(element) = elements.get(index) {
                let new_element = if definite {
                  value
                } else if let Some(element) = *element {
                  analyzer.factory.union((element, value))
                } else {
                  break 'known;
                };
                elements.set(index, Some(new_element), analyzer.allocator);
              } else if definite
                && index < MAX_TRACKED_ARRAY_LENGTH
                && self.rest.borrow().is_empty()
              {
                for _ in elements.len()..index {
                  elements.push(None);
                }
                elements.push(Some(value));
              } else {
                break 'known;
              }
            } else if key_str == "length" {
              let length = value
                .get_literal(analyzer)
                .and_then(LiteralValue::to_number)
                .map(|length| length.0);
              let Some(length) = length.filter(|length| {
                (0.0..=f64::from(u32::MAX)).contains(length) && length.fract() == 0.0
              }) else {
                if analyzer.config.preserve_exceptions
                  || value.test_typeof().intersects(TypeofResult::Object | TypeofResult::Function)
                {
                  self.include(analyzer);
                  return escaped::set_property(analyzer, dep, key, value);
                }
                break 'known;
              };
              if !trackable || !definite || length > MAX_TRACKED_ARRAY_LENGTH as f64 {
                break 'known;
              }
              let length = length as usize;
              let mut elements = self.elements.borrow_mut();
              let mut rest = self.rest.borrow_mut();
              if elements.len() < length && !rest.is_empty() {
                break 'known;
              }
              if elements.len() != length || !rest.is_empty() {
                elements.truncate(length, analyzer.allocator);
                rest.clear(analyzer.allocator);
                for _ in elements.len()..length {
                  elements.push(None);
                }
                self.deps.borrow_mut().push(analyzer.dep((deps, value)));
              }
            } else {
              break 'known;
            }
          }
          LiteralValue::Symbol(_key) => {
            // TODO: Support symbol properties
            break 'known;
          }
          _ => unreachable!("Invalid property key"),
        }
      }
      return;
    }

    // Unknown
    self.deps.borrow_mut().push(analyzer.dep((deps, value)));
    self.version.untrack();
  }

  fn enumerate_properties(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
  ) -> EnumeratedProperties<'a> {
    if analyzer.read_is_dynamic(self.cf_scope.0) {
      analyzer.include(self);
    }
    if self.included.get() {
      return escaped::enumerate_properties(self, analyzer, dep);
    }

    analyzer.track_read(self.cf_scope.0, ReadWriteTarget::Array(self.id), None);

    if !self.version.trackable() {
      return EnumeratedProperties {
        known: Default::default(),
        unknown: Some(analyzer.factory.unknown),
        dep: analyzer.dep((self, dep)),
      };
    }

    let mut known = FxHashMap::default();
    for (i, element) in self.elements.borrow().iter().enumerate() {
      let Some(element) = element else { continue };
      let i_str = i.to_string().to_atom_ref(analyzer.allocator);
      known.insert(
        PropertyKeyValue::String(i_str),
        (true, analyzer.factory.unmangable_string(i_str), *element),
      );
    }
    let rest = self.rest.borrow();
    let unknown = (!rest.is_empty()).then(|| {
      analyzer.factory.union(allocator::Vec::from_iter_in(rest.iter().copied(), analyzer.allocator))
    });

    EnumeratedProperties { known, unknown, dep: analyzer.dep((self.deps(analyzer), dep)) }
  }

  fn delete_property(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>, key: Entity<'a>) {
    if self.included.get() {
      analyzer.track_escaped_write(ReadWriteTarget::Array(self.id));
      return escaped::delete_property(analyzer, dep, key);
    }

    // Array length is non-configurable, even when its value is writable.
    if key.test_typeof().contains(TypeofResult::String)
      && key.get_literals(analyzer).is_none_or(|keys| {
        keys
          .into_iter()
          .any(|key| matches!(key, LiteralValue::String(k, _) if k.as_str() == "length"))
      })
    {
      return escaped::delete_property(analyzer, dep, key);
    }

    let (is_exhaustive, _, exec_deps) = self.prepare_mutation(analyzer, dep);

    if is_exhaustive {
      self.include(analyzer);
      return escaped::delete_property(analyzer, dep, key);
    }

    let mut deps = self.deps.borrow_mut();
    deps.push(analyzer.dep((exec_deps, key)));
    self.version.untrack();
  }

  fn call(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    escaped::call(self, analyzer, dep, this, args)
  }

  fn construct(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    escaped::construct(self, analyzer, dep, args)
  }

  fn jsx(&'a self, analyzer: &mut Analyzer<'a>, props: Entity<'a>) -> Entity<'a> {
    escaped::jsx(self, analyzer, props)
  }

  fn r#await(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) -> Entity<'a> {
    if self.included.get() {
      return escaped::r#await(analyzer, dep);
    }
    analyzer.factory.computed(self.into(), dep)
  }

  fn may_call_custom_iterator(&'a self) -> bool {
    // Symbol writes and unknown mutations invalidate the tracked elements.
    self.included.get() || !self.version.trackable()
  }

  fn iterate(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) -> AbstractIterator<'a> {
    if analyzer.read_is_dynamic(self.cf_scope.0) {
      self.include(analyzer);
    }
    // A changed prototype can replace the iterator even for dense arrays.
    if analyzer.builtins.array_prototype.has_escaped(analyzer) {
      analyzer.include((self, dep));
      analyzer.global_effect();
    }
    // Iterators perform a property read even for holes.
    if self.elements.borrow().iter().any(Option::is_none)
      && ObjectPrototype::Builtin(&analyzer.builtins.prototypes.array)
        .may_have_unknown_accessors(analyzer)
    {
      analyzer.include((self, dep));
      analyzer.global_effect();
    }
    if self.included.get() {
      return escaped::iterate(analyzer, dep);
    }

    analyzer.track_read(self.cf_scope.0, ReadWriteTarget::Array(self.id), None);

    if !self.version.trackable() {
      return (
        vec![],
        Some(analyzer.factory.unknown),
        analyzer.dep((self, dep)),
        Default::default(),
      );
    }

    (
      self
        .elements
        .borrow()
        .iter()
        .map(|element| element.unwrap_or(analyzer.factory.undefined))
        .collect(),
      analyzer.factory.try_union(allocator::Vec::from_iter_in(
        self.rest.borrow().iter().copied(),
        analyzer.allocator,
      )),
      analyzer.dep((self.deps(analyzer), dep)),
      vec![self],
    )
  }

  fn coerce_string(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    if self.included.get() {
      return escaped::coerce_string(analyzer);
    }
    analyzer.factory.computed_unknown_string(self)
  }

  fn coerce_number(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    if self.included.get() {
      return escaped::coerce_numeric(analyzer);
    }
    analyzer.factory.computed_unknown(self)
  }

  fn coerce_primitive(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.r#true
  }

  fn coerce_property_key(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    self.coerce_string(analyzer)
  }

  fn coerce_jsx_child(&'a self, _analyzer: &Analyzer<'a>) -> Entity<'a> {
    self.into()
  }

  fn test_typeof(&self) -> TypeofResult {
    TypeofResult::Object
  }

  fn test_truthy(&self) -> Option<bool> {
    Some(true)
  }

  fn test_nullish(&self) -> Option<bool> {
    Some(false)
  }

  fn may_call_proxy_trap(&'a self, check_proto: bool) -> bool {
    check_proto && !self.version.trackable()
  }

  fn track_shape_read(&'a self, analyzer: &mut Analyzer<'a>, _key: Option<PropertyKeyValue<'a>>) {
    if analyzer.read_is_dynamic(self.cf_scope.0) {
      self.include(analyzer);
      return;
    }
    if !self.included.get() {
      analyzer.track_read(self.cf_scope.0, ReadWriteTarget::Array(self.id), None);
    }
  }

  fn test_has_own(&self, key: PropertyKeyValue<'a>, check_proto: bool) -> Option<bool> {
    if self.included.get() || !self.version.trackable() {
      return None;
    }
    if let PropertyKeyValue::String(key) = key {
      if key == "length" {
        return Some(true);
      }
      if let Some(index) = array_index(key) {
        if let Some(element) = self.elements.borrow().get(index) {
          if element.is_some() {
            return Some(true);
          }
        } else if !self.rest.borrow().is_empty() {
          return None;
        }
      }
    }
    if check_proto { None } else { Some(false) }
  }

  fn as_cacheable(&self, _factory: &Factory<'a>) -> Option<Cacheable<'a>> {
    Some(Cacheable::Array(self.id))
  }
}

impl<'a> ArrayValue<'a> {
  fn may_hit_inherited_accessor(&self, analyzer: &mut Analyzer<'a>, key: Entity<'a>) -> bool {
    // A present index and length are own properties. A hole or missing
    // index may instead invoke an inherited getter or setter.
    if let Some(LiteralValue::String(name, _)) = key.get_literal(analyzer)
      && (name.as_str() == "length"
        || self.version.trackable()
          && array_index(name)
            .is_some_and(|i| self.elements.borrow().get(i).is_some_and(Option::is_some)))
    {
      return false;
    }
    ObjectPrototype::Builtin(&analyzer.builtins.prototypes.array)
      .may_have_unknown_accessors(analyzer)
  }

  pub fn push_element(&self, element: Entity<'a>) {
    if self.rest.borrow().is_empty() {
      self.elements.borrow_mut().push(Some(element));
    } else {
      self.init_rest(element);
    }
  }

  pub fn push_hole(&self) {
    debug_assert!(self.rest.borrow().is_empty());
    self.elements.borrow_mut().push(None);
  }

  pub fn init_rest(&self, rest: Entity<'a>) {
    self.rest.borrow_mut().push(rest);
  }

  pub fn get_length(&self) -> Option<usize> {
    if self.rest.borrow().is_empty() { Some(self.elements.borrow().len()) } else { None }
  }

  fn prepare_mutation(
    &self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
  ) -> (bool, bool, DepVec<'a>) {
    let target_depth = analyzer.find_first_different_cf_scope_for_object(self.cf_scope);

    let mut is_exhaustive = false;
    let mut non_det = false;
    let mut exec_deps = analyzer.factory.vec1(dep);
    for scope in analyzer.scoping.cf.iter_stack_mut().skip(target_depth) {
      is_exhaustive |= scope.is_exhaustive();
      non_det |= scope.non_det();
      if let Some(dep) = scope.deps.collect(analyzer.factory) {
        exec_deps.push(dep);
      }
    }

    analyzer.track_write(target_depth, ReadWriteTarget::Array(self.id));
    analyzer.request_exhaustive_callbacks(ReadWriteTarget::Array(self.id));

    (is_exhaustive, non_det, exec_deps)
  }

  fn deps(&self, analyzer: &Analyzer<'a>) -> Option<Dep<'a>> {
    self.deps.borrow_mut().collect(analyzer.factory)
  }
}

impl<'a> Analyzer<'a> {
  pub fn new_empty_array(&mut self) -> &'a mut ArrayValue<'a> {
    let cf_scope = self.current_cf_scope_ver();
    self.factory.alloc(ArrayValue {
      id: self.factory.alloc_object_id(),
      included: Cell::new(false),
      version: Version::default(),
      deps: RefCell::new(DepCollector::new(self.factory.vec())),
      cf_scope,
      elements: RefCell::new(SnapshotVec::new(self.allocator)),
      rest: RefCell::new(SnapshotVec::new(self.allocator)),
    })
  }
}
