mod globals;
mod import_meta;
mod known_modules;
mod prototypes;
mod react;
mod utils;

use known_modules::KnownModule;
pub use prototypes::BuiltinPrototype;
use prototypes::BuiltinPrototypes;
use react::AnalyzerDataForReact;
use rustc_hash::FxHashMap;

use crate::{
  TreeShakeConfig,
  analyzer::Factory,
  entity::Entity,
  value::{ObjectPropertyValue, ObjectPrototype, ObjectValue},
};

pub struct Builtins<'a> {
  pub config: &'a TreeShakeConfig,
  pub factory: &'a Factory<'a>,

  pub prototypes: &'a BuiltinPrototypes<'a>,
  pub object_prototype: &'a ObjectValue<'a>,
  pub array_prototype: &'a ObjectValue<'a>,
  pub function_prototype: &'a ObjectValue<'a>,
  pub globals: FxHashMap<&'static str, Entity<'a>>,
  pub known_modules: FxHashMap<&'static str, KnownModule<'a>>,

  pub react_data: AnalyzerDataForReact<'a>,
}

impl<'a> Builtins<'a> {
  pub(crate) fn tracked_prototype(&self, name: &str) -> Option<&'a ObjectValue<'a>> {
    match name {
      "Object" => Some(self.object_prototype),
      "Array" => Some(self.array_prototype),
      "Function" => Some(self.function_prototype),
      _ => None,
    }
  }

  // An unknown receiver can still expose a tracked prototype for mutation.
  pub(crate) fn with_possible_prototypes(&self, result: Entity<'a>) -> Entity<'a> {
    let result = self.factory.union((result, self.function_prototype.into()));
    let result = self.factory.union((result, self.array_prototype.into()));
    self.factory.union((result, self.object_prototype.into()))
  }

  pub fn new(config: &'a TreeShakeConfig, factory: &'a Factory<'a>) -> Self {
    let prototypes = Self::create_builtin_prototypes(factory);
    let object_prototype = factory.global_namespace(ObjectPrototype::ImplicitOrNull);
    object_prototype.init_rest(factory, ObjectPropertyValue::Field(factory.unknown, true));
    let array_prototype = factory.global_namespace(ObjectPrototype::Builtin(&prototypes.object));
    array_prototype.init_rest(factory, ObjectPropertyValue::Field(factory.unknown, true));
    let function_prototype =
      factory.global_namespace(ObjectPrototype::Builtin(&prototypes.function));
    function_prototype.is_builtin_function = true;
    function_prototype.init_rest(factory, ObjectPropertyValue::Field(factory.unknown, true));
    let mut builtins = Self {
      config,
      factory,

      prototypes,
      object_prototype,
      array_prototype,
      function_prototype,
      globals: Default::default(),       // Initialize later
      known_modules: Default::default(), // Initialize later

      react_data: Default::default(),
    };
    builtins.init_globals();
    builtins.init_known_modules();
    builtins
  }
}
