use std::cell::{Cell, RefCell};

use super::{
  AbstractIterator, ArgumentsValue, EnumeratedProperties, TypeofResult, Value, ValueTrait,
  cacheable::Cacheable, escaped,
};
use crate::{
  analyzer::{Analyzer, Factory},
  builtin_atom, builtin_string,
  dep::{CustomDepTrait, Dep, DepVec},
  entity::Entity,
  use_included_flag,
  utils::CalleeInfo,
  value::{ObjectId, ObjectPrototype, PropertyKeyValue},
};

#[derive(Debug, Clone, Copy)]
pub struct ComponentFrame<'a> {
  pub id: ObjectId,
  pub callee: Option<&'a CalleeInfo<'a>>,
}

#[derive(Debug)]
struct ComponentResult<'a> {
  frame: ComponentFrame<'a>,
  result: Entity<'a>,
}

impl<'a> CustomDepTrait<'a> for ComponentResult<'a> {
  fn include(&self, analyzer: &mut Analyzer<'a>) {
    // The call scope is gone by the time React renders the returned children.
    // Track each component separately, even when the tag is a union.
    analyzer.builtins.react_data.render_stack.push(self.frame);
    analyzer.include(self.result);
    analyzer.builtins.react_data.render_stack.pop();
  }
}

impl<'a> Analyzer<'a> {
  pub(crate) fn create_react_element(
    &mut self,
    dep: Dep<'a>,
    tag: Entity<'a>,
    props: Entity<'a>,
  ) -> Entity<'a> {
    // React can read defaultProps at element creation, before any later
    // assignment or deletion. Whether it supplies them depends on the runtime.
    let defaults = PropertyKeyValue::String(builtin_atom!("defaultProps"));
    if tag.test_typeof().intersects(TypeofResult::Function)
      && tag.test_has_own(self, defaults, false) != Some(false)
    {
      // Even an unused element can invoke a static accessor.
      self.include((dep, tag, props));
      self.global_effect();
      return self.factory.unknown;
    }
    let props = self.factory.computed(props, dep);
    self.factory.computed(self.factory.react_element(tag, props), dep)
  }

  pub(super) fn render_component(
    &mut self,
    component: Value<'a>,
    frame: Option<ComponentFrame<'a>>,
    props: Entity<'a>,
  ) -> Entity<'a> {
    // The function object identifies a closure, unlike the JSX site or function declaration.
    if let Some(frame) = frame {
      let stack = &self.builtins.react_data.render_stack;
      let depth = stack.iter().filter(|active| active.id == frame.id).count();
      if depth >= self.config.max_recursion_depth.max(1) {
        return escaped::jsx(component, self, props);
      }
    }
    let result = component.call(
      self,
      self.factory.no_dep,
      self.factory.unknown,
      self.factory.arguments(self.factory.alloc([props]), None),
    );
    match frame {
      Some(frame) => self.factory.computed_unknown(ComponentResult { frame, result }),
      None => result,
    }
  }
}

#[derive(Debug)]
pub struct ReactElementValue<'a> {
  id: ObjectId,
  pub included: Cell<bool>,
  pub tag: Entity<'a>,
  pub props: Entity<'a>,
  pub deps: RefCell<DepVec<'a>>,
}

impl<'a> ValueTrait<'a> for ReactElementValue<'a> {
  fn include(&'a self, analyzer: &mut Analyzer<'a>) {
    use_included_flag!(self);

    for dep in self.deps.borrow_mut().drain(..) {
      analyzer.include(dep);
    }

    let tag = self.tag;
    let props = self.props;
    // Is this the best way to handle this?
    let group_id = analyzer.mangler.new_object_group();
    analyzer.exec_included_fn("React_blackbox", move |analyzer| {
      let copied_props = analyzer.new_empty_object(
        ObjectPrototype::Builtin(&analyzer.builtins.prototypes.object),
        Some(group_id),
      );
      copied_props.init_spread(analyzer, analyzer.factory.no_dep, props);
      // React consumes the key even when the component reads no props.
      // Read special props from the copy so getters in the input run only once.
      let props = Entity::from(&*copied_props);
      let key = builtin_string!("key");
      let value = props.get_property(analyzer, analyzer.factory.no_dep, key);
      let reference = props.get_property(analyzer, analyzer.factory.no_dep, builtin_string!("ref"));
      analyzer.include((value, reference));
      // Development builds can expose a non-enumerable warning getter even
      // when the JSX runtime received the key separately from props.
      copied_props.init_property(
        analyzer,
        oxc::ast::ast::PropertyKind::Init,
        key,
        analyzer.factory.undefined,
        true,
      );
      {
        let mut fields = copied_props.keyed.borrow_mut();
        let key = fields.get_mut(&PropertyKeyValue::String(builtin_atom!("key"))).unwrap();
        key.definite = false;
        key.enumerable = false;
        // React 19 passes ref as a prop. React 18 can omit it.
        if let Some(reference) = fields.get_mut(&PropertyKeyValue::String(builtin_atom!("ref"))) {
          reference.definite = false;
        }
      }
      tag.jsx(analyzer, props)
    });
  }

  fn unknown_mutate(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) {
    if self.included.get() {
      return escaped::unknown_mutate(analyzer, dep);
    }

    self.deps.borrow_mut().push(dep);
  }

  fn get_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
  ) -> Entity<'a> {
    escaped::get_property(self, analyzer, dep, key)
  }

  fn set_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
    value: Entity<'a>,
  ) {
    self.include(analyzer);
    escaped::set_property(analyzer, dep, key, value)
  }

  fn enumerate_properties(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
  ) -> EnumeratedProperties<'a> {
    if analyzer.config.unknown_property_read_side_effects {
      self.include(analyzer);
    }
    escaped::enumerate_properties(self, analyzer, dep)
  }

  fn delete_property(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>, key: Entity<'a>) {
    self.include(analyzer);
    escaped::delete_property(analyzer, dep, key)
  }

  fn call(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    analyzer.throw_builtin_error("Cannot call a React element");
    if analyzer.config.preserve_exceptions {
      escaped::call(self, analyzer, dep, this, args)
    } else {
      analyzer.factory.computed_never(dep)
    }
  }

  fn construct(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    analyzer.throw_builtin_error("Cannot call a React element");
    if analyzer.config.preserve_exceptions {
      escaped::construct(self, analyzer, dep, args)
    } else {
      analyzer.factory.computed_never(dep)
    }
  }

  fn jsx(&'a self, analyzer: &mut Analyzer<'a>, props: Entity<'a>) -> Entity<'a> {
    analyzer.throw_builtin_error("Cannot call a React element");
    if analyzer.config.preserve_exceptions {
      escaped::jsx(self, analyzer, props)
    } else {
      analyzer.factory.never
    }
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
    analyzer.factory.computed_unknown_string(self)
  }

  fn coerce_number(&'a self, _analyzer: &Analyzer<'a>) -> Entity<'a> {
    self.into()
  }

  fn coerce_primitive(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    match self.test_truthy() {
      Some(val) => analyzer.factory.boolean(val),
      None => analyzer.factory.unknown_boolean,
    }
  }

  fn coerce_property_key(&'a self, _analyzer: &Analyzer<'a>) -> Entity<'a> {
    self.into()
  }

  fn coerce_jsx_child(&'a self, _analyzer: &Analyzer<'a>) -> Entity<'a> {
    self.into()
  }

  fn get_constructor_prototype(
    &'a self,
    _analyzer: &mut Analyzer<'a>,
    _dep: Dep<'a>,
  ) -> Option<(Dep<'a>, ObjectPrototype<'a>, ObjectPrototype<'a>)> {
    None
  }

  fn test_typeof(&self) -> TypeofResult {
    TypeofResult::_Unknown
  }

  fn test_truthy(&self) -> Option<bool> {
    None
  }

  fn test_nullish(&self) -> Option<bool> {
    None
  }

  fn test_has_own(
    &self,
    _key: crate::value::PropertyKeyValue<'a>,
    _check_proto: bool,
  ) -> Option<bool> {
    None
  }

  fn as_union_key(&self, _factory: &Factory<'a>) -> Option<Cacheable<'a>> {
    Some(Cacheable::Object(self.id))
  }

  fn as_cacheable(&self, _factory: &Factory<'a>) -> Option<Cacheable<'a>> {
    None
  }
}

impl<'a> crate::analyzer::Factory<'a> {
  pub fn react_element(&self, tag: Entity<'a>, props: Entity<'a>) -> Entity<'a> {
    self
      .alloc(ReactElementValue {
        id: self.alloc_object_id(),
        included: Cell::new(false),
        tag,
        props,
        deps: RefCell::new(self.vec()),
      })
      .into()
  }
}
