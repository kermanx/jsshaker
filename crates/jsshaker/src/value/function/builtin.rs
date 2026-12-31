use std::{cell::Cell, fmt::Debug};

use super::super::{
  AbstractIterator, ArgumentsValue, EnumeratedProperties, LiteralValue, ObjectPrototype,
  ObjectValue, PropertyKeyValue, TypeofResult, ValueTrait, cacheable::Cacheable, escaped,
  never::NeverValue, react_element::ComponentFrame,
};
use crate::{
  analyzer::{
    Analyzer, Factory,
    rw_tracking::{ReadWriteTarget, TrackReadCacheable},
  },
  builtin_string,
  dep::Dep,
  entity::Entity,
  use_included_flag,
};

trait BuiltinFnImpl<'a>: Debug {
  const SHARED: bool = false;

  fn name(&self) -> &'static str;
  fn properties_changed(&self) -> &Cell<bool>;

  fn mutable_statics(&self) -> Option<&'a ObjectValue<'a>> {
    self.statics().filter(|object| !object.immutable)
  }

  // A write through any alias can shadow a modeled method (even .call).
  // Keep the callable itself known and invalidate only property reads.
  fn invalidate_properties(&self, analyzer: &mut Analyzer<'a>) {
    if !self.properties_changed().replace(true) {
      let target = ReadWriteTarget::BuiltinProperties(self.name());
      analyzer.track_write(0, target);
      analyzer.request_exhaustive_callbacks(target);
    }
  }

  fn statics(&self) -> Option<&'a ObjectValue<'a>> {
    None
  }
  fn call_impl(
    &self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a>;
  fn include(&'a self, _analyzer: &mut Analyzer<'a>) {}
}

impl<'a, T: BuiltinFnImpl<'a>> ValueTrait<'a> for T {
  fn include(&'a self, analyzer: &mut Analyzer<'a>) {
    // An alias can escape through object fields, arrays or callback returns.
    if let Some(object) = self.statics() {
      object.include(analyzer);
    }
    if self.mutable_statics().is_none() {
      self.invalidate_properties(analyzer);
    }
    self.include(analyzer);
  }

  fn unknown_mutate(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) {
    if let Some(object) = self.mutable_statics() {
      object.unknown_mutate(analyzer, dep);
    } else {
      self.invalidate_properties(analyzer);
    }
  }

  fn track_shape_read(&'a self, analyzer: &mut Analyzer<'a>, _key: Option<PropertyKeyValue<'a>>) {
    if self.mutable_statics().is_none() && !self.properties_changed().get() {
      analyzer.track_read(
        analyzer.factory.root_cf_scope.unwrap(),
        ReadWriteTarget::BuiltinProperties(self.name()),
        Some(TrackReadCacheable::InvalidatedBy(self.properties_changed())),
      );
    }
  }

  fn get_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
  ) -> Entity<'a> {
    if super::may_be_restricted(analyzer, key, false) {
      analyzer.include((dep, key));
      analyzer.global_effect();
    }
    // These constructors keep their non-writable, non-configurable
    // prototype slot even after the constructor itself escapes.
    if let Some(prototype) = analyzer.builtins.tracked_prototype(self.name()) {
      if matches!(key.get_literal(analyzer), Some(LiteralValue::String(k, _)) if k.as_str() == "prototype")
      {
        return analyzer.factory.computed(prototype.into(), (dep, key));
      }
      if key.get_literals(analyzer).is_none_or(|keys| {
        keys
          .into_iter()
          .any(|k| matches!(k, LiteralValue::String(k, _) if k.as_str() == "prototype"))
      }) {
        let value = escaped::get_property(self, analyzer, dep, key);
        return analyzer.factory.union((value, prototype.into()));
      }
    }
    if self.properties_changed().get() {
      return escaped::get_property(self, analyzer, dep, key);
    }
    self.track_shape_read(analyzer, None);
    if let Some(object) = self.statics() {
      object.get_property(analyzer, self, dep, key)
    } else if analyzer.builtins.function_prototype.has_escaped(analyzer) {
      escaped::get_property(self, analyzer, dep, key)
    } else {
      analyzer.builtins.prototypes.function.get_property(analyzer, self.into(), key, dep)
    }
  }

  fn set_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
    value: Entity<'a>,
  ) {
    if let Some(object) = self.mutable_statics() {
      object.set_property(analyzer, dep, key, value)
    } else {
      self.invalidate_properties(analyzer);
      escaped::set_property(analyzer, dep, key, value)
    }
  }

  fn delete_property(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>, key: Entity<'a>) {
    if let Some(object) = self.mutable_statics() {
      object.delete_property(analyzer, dep, key)
    } else {
      self.invalidate_properties(analyzer);
      escaped::delete_property(analyzer, dep, key)
    }
  }

  fn enumerate_properties(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
  ) -> EnumeratedProperties<'a> {
    if self.properties_changed().get() {
      return escaped::enumerate_properties(self, analyzer, dep);
    }
    self.track_shape_read(analyzer, None);
    EnumeratedProperties { known: Default::default(), unknown: None, dep }
  }

  fn call(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    #[cfg(feature = "flame")]
    let _scope_guard = flame::start_guard(self.name());
    analyzer.with_analysis_frame(|analyzer| self.call_impl(analyzer, dep, this, args))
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
    let frame =
      self.statics().map(|statics| ComponentFrame { id: statics.object_id(), callee: None });
    analyzer.render_component(self, frame, props)
  }

  fn r#await(&'a self, _analyzer: &mut Analyzer<'a>, _dep: Dep<'a>) -> Entity<'a> {
    self.into()
  }

  fn iterate(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) -> AbstractIterator<'a> {
    analyzer.throw_builtin_error("Cannot iterate over function");
    if analyzer.config.preserve_exceptions {
      escaped::iterate(analyzer, dep)
    } else {
      NeverValue.iterate(analyzer, dep)
    }
  }

  fn coerce_string(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.computed_unknown_string(self)
  }

  fn coerce_number(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.nan
  }

  fn coerce_primitive(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.r#true
  }

  fn coerce_property_key(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    self.coerce_string(analyzer)
  }

  fn coerce_jsx_child(&'a self, _analyzer: &Analyzer<'a>) -> Entity<'a> {
    // TODO: analyzer.thrown_builtin_error("Functions are not valid JSX children");
    builtin_string!("")
  }

  fn get_constructor_prototype(
    &'a self,
    _analyzer: &mut Analyzer<'a>,
    _dep: Dep<'a>,
  ) -> Option<(Dep<'a>, ObjectPrototype<'a>, ObjectPrototype<'a>)> {
    None
  }

  fn is_shared_value(&self) -> bool {
    T::SHARED
  }

  fn test_typeof(&self) -> TypeofResult {
    TypeofResult::Function
  }

  fn test_truthy(&self) -> Option<bool> {
    Some(true)
  }

  fn test_nullish(&self) -> Option<bool> {
    Some(false)
  }

  fn test_has_own(&self, key: PropertyKeyValue<'a>, check_proto: bool) -> Option<bool> {
    self.statics().filter(|_| !self.properties_changed().get())?.test_has_own(key, check_proto)
  }

  fn as_cacheable(&self, _factory: &Factory<'a>) -> Option<Cacheable<'a>> {
    Some(Cacheable::BuiltinFn(self.name()))
  }
}

pub trait BuiltinFnImplementation<'a>:
  Fn(&mut Analyzer<'a>, Dep<'a>, Entity<'a>, ArgumentsValue<'a>) -> Entity<'a>
{
}
impl<'a, T: Fn(&mut Analyzer<'a>, Dep<'a>, Entity<'a>, ArgumentsValue<'a>) -> Entity<'a>>
  BuiltinFnImplementation<'a> for T
{
}

#[derive(Clone)]
pub struct ImplementedBuiltinFnValue<'a, F: BuiltinFnImplementation<'a> + 'a> {
  pub name: &'static str,
  pub implementation: F,
  pub statics: Option<&'a ObjectValue<'a>>,
  pub included: Cell<bool>,
  changed: Cell<bool>,
}

impl<'a, F: BuiltinFnImplementation<'a> + 'a> Debug for ImplementedBuiltinFnValue<'a, F> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("ImplementedBuiltinFnValue").finish()
  }
}

impl<'a, F: BuiltinFnImplementation<'a> + 'a> BuiltinFnImpl<'a>
  for ImplementedBuiltinFnValue<'a, F>
{
  fn properties_changed(&self) -> &Cell<bool> {
    &self.changed
  }
  fn name(&self) -> &'static str {
    self.name
  }
  fn statics(&self) -> Option<&'a ObjectValue<'a>> {
    self.statics
  }
  fn call_impl(
    &self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    (self.implementation)(analyzer, dep, this, args)
  }
  fn include(&'a self, analyzer: &mut Analyzer<'a>) {
    use_included_flag!(self);

    let name = self.name;

    analyzer.exec_included_fn(name, move |analyzer| {
      self.call_impl(
        analyzer,
        analyzer.factory.no_dep,
        analyzer.factory.unknown,
        analyzer.factory.unknown_arguments,
      )
    });
  }
}

#[derive(Debug, Clone)]
pub struct PureBuiltinFnValue<'a> {
  name: &'static str,
  return_value: Entity<'a>,
  changed: Cell<bool>,
}

impl<'a> BuiltinFnImpl<'a> for PureBuiltinFnValue<'a> {
  // Different functions with the same return type share one abstract value.
  const SHARED: bool = true;

  fn properties_changed(&self) -> &Cell<bool> {
    &self.changed
  }
  fn name(&self) -> &'static str {
    self.name
  }
  fn call_impl(
    &self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    let dep = if this.as_object().is_some_and(|object| object.global_namespace)
      || matches!(this.as_cacheable(analyzer.factory), Some(Cacheable::BuiltinFn(_)))
    {
      analyzer.dep((dep, this.get_shallow_dep(analyzer.factory), args))
    } else {
      let dep = analyzer.dep((dep, this, args));
      this.unknown_mutate(analyzer, dep);
      dep
    };
    args.unknown_mutate(analyzer, dep);
    analyzer.factory.computed(self.return_value, dep)
  }
}

impl<'a> PureBuiltinFnValue<'a> {
  pub fn new(name: &'static str, return_value: Entity<'a>) -> Self {
    Self { name, return_value, changed: Cell::new(false) }
  }
}

impl<'a> crate::analyzer::Factory<'a> {
  pub fn implemented_builtin_fn<F: BuiltinFnImplementation<'a> + 'a>(
    &self,
    name: &'static str,
    implementation: F,
  ) -> Entity<'a> {
    self
      .alloc(ImplementedBuiltinFnValue {
        name,
        implementation,
        statics: None,
        changed: Cell::new(false),
        included: Cell::new(true),
      })
      .into()
  }

  pub fn implemented_builtin_fn_with_statics<F: BuiltinFnImplementation<'a> + 'a>(
    &self,
    name: &'static str,
    implementation: F,
    statics: &'a ObjectValue<'a>,
  ) -> Entity<'a> {
    self
      .alloc(ImplementedBuiltinFnValue {
        name,
        implementation,
        statics: Some(statics),
        changed: Cell::new(false),
        included: Cell::new(true),
      })
      .into()
  }
}
