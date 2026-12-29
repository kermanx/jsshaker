use oxc::ast::ast::PropertyKind;

use crate::{
  analyzer::{Analyzer, Factory},
  builtin_string,
  entity::Entity,
  value::{ArgumentsValue, ObjectPrototype, ObjectValue},
};

pub fn create_react_create_element_impl<'a>(factory: &'a Factory<'a>) -> Entity<'a> {
  factory.implemented_builtin_fn("React::createElement", |analyzer, dep, _this, args| {
    let tag = args.get(analyzer, 0);
    let config = args.get(analyzer, 1);
    let group = analyzer.mangler.new_object_group();
    let props = &*analyzer.new_empty_object(
      ObjectPrototype::Builtin(&analyzer.builtins.prototypes.object),
      Some(group),
    );
    if config.test_nullish() != Some(true) {
      props.init_spread(analyzer, analyzer.factory.no_dep, config);
    }

    let children =
      ArgumentsValue { elements: args.elements.get(2..).unwrap_or_default(), rest: args.rest };
    analyzer.init_react_children(props, children);
    let props = Entity::from(props);

    // Special prop: ref
    let r#ref = props.get_property(analyzer, analyzer.factory.no_dep, builtin_string!("ref"));
    if r#ref.test_nullish() != Some(true) {
      // TODO: currently we haven't implemented useRef, so we just consider it as a callback
      analyzer.exec_included_fn("React_ref", move |analyzer| {
        r#ref.call(
          analyzer,
          analyzer.factory.no_dep,
          analyzer.factory.unknown,
          analyzer.factory.unknown_arguments,
        )
      });
    }

    // Special prop: key
    let key = props.get_property(analyzer, analyzer.factory.no_dep, builtin_string!("key"));
    if r#ref.test_nullish() != Some(true) {
      analyzer.include(key);
    }

    let element = analyzer.factory.react_element(tag, analyzer.factory.computed(props, dep));
    analyzer.factory.computed(element, dep)
  })
}

impl<'a> Analyzer<'a> {
  pub fn init_react_children(&mut self, props: &'a ObjectValue<'a>, children: ArgumentsValue<'a>) {
    let key =
      *self.builtins.react_data.key_children.get_or_insert_with(|| builtin_string!("children"));
    // React keeps config.children if there are no child arguments. A single
    // child, including a render function, is passed directly.
    let value = match (children.elements, children.rest) {
      ([], None) => return,
      ([child], None) => *child,
      // A spread with unknown length can change the shape of children.
      ([], Some(rest)) => {
        let original = Entity::from(props).get_property(self, self.factory.no_dep, key);
        self.factory.computed_unknown((original, rest))
      }
      ([_], Some(_)) => self.factory.computed_unknown(children),
      (elements, rest) => {
        let array = self.new_empty_array();
        for child in elements {
          array.push_element(*child);
        }
        if let Some(rest) = rest {
          array.init_rest(rest);
        }
        // Call argument pruning must not turn an array into a single child
        // when only an early index (or the length) is read.
        let last = elements.last().unwrap().get_shallow_dep(self.factory);
        self.factory.computed(array.into(), (last, rest))
      }
    };
    props.init_property(self, PropertyKind::Init, key, value, true);
  }
}
