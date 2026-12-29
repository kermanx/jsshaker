use super::{ArgumentsValue, UnionHint, ValueTrait, cacheable::Cacheable};
use crate::{
  analyzer::{Analyzer, Factory},
  dep::Dep,
  entity::Entity,
  value::literal::PossibleLiterals,
};

#[derive(Debug, Clone, Copy)]
pub struct NeverValue;

impl<'a> ValueTrait<'a> for NeverValue {
  fn include(&'a self, _analyzer: &mut Analyzer<'a>) {}

  fn unknown_mutate(&'a self, _analyzer: &mut Analyzer<'a>, _dep: Dep<'a>) {}

  fn get_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
  ) -> Entity<'a> {
    analyzer.factory.computed_never((dep, key))
  }
  fn set_property(
    &'a self,
    _analyzer: &mut Analyzer<'a>,
    _dep: Dep<'a>,
    _key: Entity<'a>,
    _value: Entity<'a>,
  ) {
  }
  fn enumerate_properties(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    _dep: Dep<'a>,
  ) -> super::EnumeratedProperties<'a> {
    // (Vec::new(), analyzer.factory.no_dep)
    super::EnumeratedProperties {
      known: Default::default(),
      unknown: None,
      dep: analyzer.factory.no_dep,
    }
  }
  fn delete_property(&'a self, _analyzer: &mut Analyzer<'a>, _dep: Dep<'a>, _key: Entity<'a>) {}
  fn call(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    _this: Entity<'a>,
    _args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    analyzer.factory.computed_never(dep)
  }
  fn construct(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    _args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    analyzer.factory.computed_never(dep)
  }
  fn jsx(&'a self, analyzer: &mut Analyzer<'a>, _props: Entity<'a>) -> Entity<'a> {
    analyzer.factory.never
  }
  fn r#await(&'a self, analyzer: &mut Analyzer<'a>, _dep: Dep<'a>) -> Entity<'a> {
    analyzer.factory.never
  }
  fn iterate(&'a self, analyzer: &mut Analyzer<'a>, _dep: Dep<'a>) -> super::AbstractIterator<'a> {
    (Vec::new(), None, analyzer.factory.no_dep, Default::default())
  }

  fn coerce_string(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.never
  }
  fn coerce_number(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.never
  }
  fn coerce_primitive(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.never
  }
  fn coerce_property_key(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.never
  }
  fn coerce_jsx_child(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.never
  }
  fn get_literals(&'a self, _analyzer: &Analyzer<'a>) -> Option<PossibleLiterals<'a>> {
    None
  }
  fn get_literal(&'a self, _analyzer: &Analyzer<'a>) -> Option<super::LiteralValue<'a>> {
    None
  }
  fn get_keys(
    &'a self,
    _analyzer: &Analyzer<'a>,
    _check_proto: bool,
  ) -> Option<Vec<(bool, Entity<'a>)>> {
    Some(vec![])
  }

  fn test_typeof(&self) -> super::TypeofResult {
    super::TypeofResult::_None
  }
  fn test_truthy(&self) -> Option<bool> {
    Some(false)
  }
  fn test_nullish(&self) -> Option<bool> {
    Some(false)
  }
  fn test_has_own(&self, _key: super::PropertyKeyValue<'a>, _check_proto: bool) -> Option<bool> {
    Some(false)
  }

  fn get_union_hint(&self) -> UnionHint {
    UnionHint::Never
  }

  fn as_cacheable(&self, _factory: &Factory<'a>) -> Option<Cacheable<'a>> {
    Some(Cacheable::Never)
  }
}
