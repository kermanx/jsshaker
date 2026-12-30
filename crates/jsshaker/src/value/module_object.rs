use std::cell::Cell;

use crate::{
  Analyzer,
  analyzer::Factory,
  dep::Dep,
  entity::Entity,
  module::ModuleId,
  use_included_flag,
  value::{
    AbstractIterator, ArgumentsValue, EnumeratedProperties, LiteralValue, PropertyKeyValue,
    TypeofResult, ValueTrait, cacheable::Cacheable, escaped, literal::symbol::TO_STRING_TAG,
  },
};

#[derive(Debug)]
pub struct ModuleObjectValue {
  included: Cell<bool>,
  module: ModuleId,
}

impl<'a> ValueTrait<'a> for ModuleObjectValue {
  fn include(&'a self, analyzer: &mut Analyzer<'a>) {
    use_included_flag!(self);
    analyzer.include_exports(self.module);
  }

  fn unknown_mutate(&'a self, _analyzer: &mut Analyzer<'a>, _dep: Dep<'a>) {
    // Do nothing
  }

  fn get_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
  ) -> Entity<'a> {
    let dep = analyzer.dep((dep, key));
    if let Some(key_literals) = key.get_literals(analyzer) {
      let mut result = analyzer.factory.vec();
      for &key_literal in &key_literals {
        match key_literal {
          LiteralValue::String(key, _) => {
            result.push(analyzer.get_export_value_by_name(self.module, *key, dep));
          }
          LiteralValue::Symbol(key) => result.push(if key.index() == TO_STRING_TAG {
            crate::builtin_string!("Module")
          } else {
            analyzer.factory.undefined
          }),
          _ => unreachable!("Invalid property key"),
        }
      }
      analyzer.factory.computed_union(result, (dep, key))
    } else {
      // A computed key may name an export that is still uninitialized.
      analyzer.include((self, dep, key));
      analyzer.global_effect();
      analyzer.factory.unknown
    }
  }

  fn set_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
    value: Entity<'a>,
  ) {
    // A namespace is read-only, including for names that are not exported.
    escaped::set_property(analyzer, dep, key, value);
    analyzer.throw_builtin_error("Cannot assign to a module namespace");
  }

  fn delete_property(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>, key: Entity<'a>) {
    let own = key.get_literal(analyzer).and_then(|key| match key {
      LiteralValue::String(name, _) => analyzer.include_namespace_key(self.module, *name),
      LiteralValue::Symbol(symbol) => Some(symbol.index() == TO_STRING_TAG),
      _ => unreachable!("Invalid property key"),
    });
    match own {
      Some(false) => return,
      Some(true) => analyzer.throw_builtin_error("Cannot delete a module namespace property"),
      None => self.include(analyzer),
    }
    escaped::delete_property(analyzer, dep, key);
  }

  fn enumerate_properties(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
  ) -> EnumeratedProperties<'a> {
    let Some(names) = analyzer.get_exported_names(self.module) else {
      self.include(analyzer);
      return escaped::enumerate_properties(self, analyzer, dep);
    };
    // Spreading a namespace reads each live binding at the point of the copy.
    let known = names
      .into_iter()
      .map(|name| {
        let key = &*analyzer.factory.alloc(name);
        let value = analyzer.get_export_value_by_name(self.module, name, dep);
        (PropertyKeyValue::String(key), (true, analyzer.factory.unmangable_string(key), value))
      })
      .collect();
    EnumeratedProperties { known, unknown: None, dep: analyzer.dep((self, dep)) }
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
    self.include(analyzer);
    escaped::r#await(analyzer, dep)
  }

  fn iterate(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) -> AbstractIterator<'a> {
    self.include(analyzer);
    escaped::iterate(analyzer, dep)
  }

  fn coerce_string(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    // FIXME: Special methods
    if self.included.get() {
      return escaped::coerce_string(analyzer);
    }
    analyzer.factory.computed_unknown_string(self)
  }

  fn coerce_number(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    // FIXME: Special methods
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

  fn get_keys(
    &'a self,
    analyzer: &Analyzer<'a>,
    _check_proto: bool,
  ) -> Option<Vec<(bool, Entity<'a>)>> {
    let names = analyzer.get_exported_names(self.module)?;
    Some(
      names
        .into_iter()
        .map(|name| {
          let key = analyzer.factory.unmangable_string(&*analyzer.factory.alloc(name));
          (true, analyzer.factory.computed(key, self.module))
        })
        .collect(),
    )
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

  fn test_has_own(
    &self,
    _key: crate::value::PropertyKeyValue<'a>,
    _check_proto: bool,
  ) -> Option<bool> {
    None
  }

  fn as_cacheable(&self, _factory: &Factory<'a>) -> Option<Cacheable<'a>> {
    Some(Cacheable::ModuleObject(self.module))
  }
}

impl ModuleObjectValue {
  pub fn new(module: ModuleId) -> Self {
    Self { included: Cell::new(false), module }
  }
}
