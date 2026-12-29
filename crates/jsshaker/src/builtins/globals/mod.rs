mod array_constructor;
mod constants;
mod date_constructor;
mod json_object;
mod math_object;
mod object_constructor;
mod symbol_constructor;

use oxc::span::Atom;

use super::Builtins;
use crate::value::{ObjectProperty, ObjectPropertyValue, ObjectPrototype, PropertyKeyValue};

impl Builtins<'_> {
  pub fn init_globals(&mut self) {
    self.init_global_constants();
    self.init_object_constructor();
    self.init_symbol_constructor();
    self.init_array_constructor();
    self.init_json_object();
    self.init_math_object();
    self.init_date_constructor();

    // Bare global bindings and properties reached through globalThis share one shape.
    let factory = self.factory;
    if self.config.external_global_writes {
      self.globals.insert("globalThis", factory.unknown);
      return;
    }
    let global = factory.global_namespace(ObjectPrototype::ImplicitOrNull);
    global.init_rest(factory, ObjectPropertyValue::Field(factory.unknown, true));
    self.globals.insert("globalThis", (&*global).into());
    let mut keyed = global.keyed.borrow_mut();
    for (&name, &value) in &self.globals {
      let mut field = ObjectProperty::new_in(factory.allocator);
      field.definite = true;
      field.enumerable = false;
      field.possible_values.push(ObjectPropertyValue::Field(value, true));
      keyed.insert(PropertyKeyValue::String(factory.alloc(Atom::from(name))), field);
    }
  }
}
