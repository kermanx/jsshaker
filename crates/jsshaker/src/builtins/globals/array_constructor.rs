use crate::{
  builtins::Builtins,
  entity::Entity,
  init_namespace, init_object,
  value::{ObjectPropertyValue, ObjectPrototype, TypeofResult, escaped},
};

impl<'a> Builtins<'a> {
  pub fn init_array_constructor(&mut self) {
    let factory = self.factory;

    let statics = factory.builtin_object(ObjectPrototype::Builtin(&self.prototypes.function));
    statics.init_rest(factory, ObjectPropertyValue::Field(factory.unknown, true));

    init_object!(statics, factory, {
      "prototype" => self.array_prototype.into(),
      "from" => self.create_array_from_impl(),
      "isArray" => factory.pure_fn_returns_boolean,
      "of" => self.create_array_of_impl(),
    });

    self.globals.insert(
      "Array",
      self.factory.implemented_builtin_fn_with_statics("Array", escaped::builtin_call, statics),
    );
    init_namespace!(self.array_prototype, factory, {
      "constructor" => self.globals["Array"],
    });
  }

  // Array.from and Array.of construct their receiver when possible.
  // A custom constructor may run user code and return a non-array object.
  fn may_construct_custom_array(&self, this: Entity<'a>) -> bool {
    this.test_typeof().contains(TypeofResult::Function) && !this.value_eq(self.globals["Array"])
  }

  fn create_array_from_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Array.from", |analyzer, dep, this, args| {
      if analyzer.builtins.may_construct_custom_array(this) {
        return analyzer.factory.unknown.call(analyzer, dep, this, args);
      }
      let iterable = args.get(analyzer, 0);
      let map_fn = args.get(analyzer, 1);

      // Mapping can mutate the iterable or the state observed by its iterator.
      // Keep the native call in that case instead of mapping a snapshot returned
      // by `iterated` and losing those effects.
      if map_fn.test_is_undefined() != Some(true) {
        return escaped::builtin_call(analyzer, dep, this, args);
      }

      let array = analyzer.new_empty_array();

      let (elements, rest, dep) = iterable.iterated(analyzer, dep);

      for element in elements {
        array.push_element(element);
      }

      if let Some(rest) = rest {
        array.init_rest(rest);
      }

      analyzer.factory.computed(array.into(), (this, dep))
    })
  }

  fn create_array_of_impl(&self) -> Entity<'a> {
    self.factory.implemented_builtin_fn("Array.of", |analyzer, dep, this, args| {
      if analyzer.builtins.may_construct_custom_array(this) {
        return analyzer.factory.unknown.call(analyzer, dep, this, args);
      }
      let array = analyzer.new_empty_array();

      for element in args.elements.iter() {
        array.push_element(*element);
      }

      if let Some(rest) = args.rest {
        array.init_rest(rest);
      }

      analyzer.factory.computed(array.into(), (this, dep))
    })
  }
}
