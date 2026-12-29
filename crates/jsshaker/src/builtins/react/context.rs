use std::cell::{Cell, RefCell};

use oxc::allocator;
use rustc_hash::FxHashMap;

use crate::{
  analyzer::{Analyzer, Factory, rw_tracking::ReadWriteTarget},
  builtin_string,
  dep::{CustomDepTrait, Dep},
  entity::Entity,
  init_object,
  value::{ObjectId, ObjectPropertyValue, ObjectPrototype},
};

#[derive(Debug)]
struct ReactContextData<'a> {
  object_id: ObjectId,
  included: Cell<bool>,
  default_value: Entity<'a>,
  stack: RefCell<allocator::Vec<'a, Entity<'a>>>,
  dep: Dep<'a>,
}

impl<'a> ReactContextData<'a> {
  fn get_current(&self, factory: &'a Factory<'a>) -> Entity<'a> {
    factory.computed(
      if self.included.get() {
        factory.unknown
      } else {
        self.stack.borrow().last().copied().unwrap_or(self.default_value)
      },
      self.dep,
    )
  }
}

#[derive(Debug, Default)]
pub struct ReactContexts<'a> {
  by_object: FxHashMap<ObjectId, &'a ReactContextData<'a>>,
  providers: FxHashMap<ObjectId, &'a ReactContextData<'a>>,
}

pub fn create_react_create_context_impl<'a>(factory: &'a Factory<'a>) -> Entity<'a> {
  factory.implemented_builtin_fn("React::createContext", |analyzer, dep, _this, args| {
    let default_value = args.get(analyzer, 0);
    let prototype = ObjectPrototype::Builtin(&analyzer.builtins.prototypes.object);
    let context = analyzer.new_empty_object(prototype, None);
    let provider = analyzer.new_empty_object(prototype, None);
    let data = &*factory.alloc(ReactContextData {
      object_id: context.object_id(),
      included: Cell::new(false),
      default_value,
      stack: RefCell::new(factory.vec()),
      dep,
    });
    let registry = &mut analyzer.builtins.react_data.contexts;
    registry.by_object.insert(context.object_id(), data);
    registry.providers.insert(provider.object_id(), data);

    // Only specialize rendering a Provider. React owns the rest of the shape,
    // including Consumer and its render prop, and may expose the context value.
    let opaque = factory.computed_unknown(data);
    context.init_rest(factory, ObjectPropertyValue::Field(opaque, true));
    provider.init_rest(factory, ObjectPropertyValue::Field(opaque, true));
    init_object!(context, factory, {
      "Provider" => Entity::from(&*provider),
    });

    context.into()
  })
}

impl<'a> CustomDepTrait<'a> for &'a ReactContextData<'a> {
  fn include(&self, analyzer: &mut Analyzer<'a>) {
    if self.included.replace(true) {
      return;
    }
    let stack = self.stack.replace(analyzer.factory.vec());
    analyzer.include((self.default_value, self.dep));
    for value in stack {
      analyzer.include(value);
    }
  }
}

impl<'a> Analyzer<'a> {
  pub(crate) fn render_context_provider(
    &mut self,
    provider: ObjectId,
    props: Entity<'a>,
  ) -> Option<Entity<'a>> {
    let data = *self.builtins.react_data.contexts.providers.get(&provider)?;
    let value = props.get_property(self, self.factory.no_dep, builtin_string!("value"));
    if data.included.get() {
      self.include(value);
    } else {
      // Reentrant consumers can force the context to escape during the read.
      data.stack.borrow_mut().push(self.factory.computed_unknown(value));
      if self.request_exhaustive_callbacks(ReadWriteTarget::ObjectAll(data.object_id)) {
        self.include(data);
      } else {
        self.include(data.dep);
        if let Some(current) = data.stack.borrow_mut().last_mut() {
          *current = value;
        }
      }
    }

    let children = props.get_property(self, self.factory.no_dep, builtin_string!("children"));
    children.include(self);
    data.stack.borrow_mut().pop();
    Some(self.factory.unknown)
  }
}

pub fn create_react_use_context_impl<'a>(factory: &'a Factory<'a>) -> Entity<'a> {
  factory.implemented_builtin_fn("React::useContext", move |analyzer, dep, _this, args| {
    let context = args.get(analyzer, 0);
    if let Some(object) = context.as_object()
      && let Some(&data) = analyzer.builtins.react_data.contexts.by_object.get(&object.object_id())
    {
      analyzer.track_read(object.cf_scope.0, ReadWriteTarget::ObjectAll(object.object_id()), None);
      factory.computed(data.get_current(factory), (context.get_shallow_dep(factory), dep))
    } else {
      factory.computed_unknown((context, dep))
    }
  })
}
