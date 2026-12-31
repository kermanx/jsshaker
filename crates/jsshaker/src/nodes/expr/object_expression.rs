use oxc::{
  ast::ast::{
    Expression, ObjectExpression, ObjectProperty, ObjectPropertyKind, PropertyKind, SpreadElement,
  },
  span::{GetSpan, SPAN},
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, build_effect, entity::Entity, transformer::Transformer,
  value::ObjectPrototype,
};

impl<'a> Analyzer<'a> {
  pub fn exec_object_expression(&mut self, node: &'a ObjectExpression) -> Entity<'a> {
    let object = self.use_mangable_plain_object(AstKind2::ObjectExpression(node));

    for property in &node.properties {
      match property {
        ObjectPropertyKind::ObjectProperty(node) => {
          let key_dep = AstKind2::ObjectPropertyKey(node);
          let value_dep = AstKind2::ObjectProperty(node);
          if node.computed {
            self.push_dependent_cf_scope(key_dep);
          }
          let key = self.exec_property_key(&node.key, None);
          let value = self.exec_expression(&node.value);
          if node.computed {
            self.pop_cf_scope();
            // Emitting a value or either expression's effects also emits
            // this key, even if a previous definition owns the insertion slot.
            self.add_assoc_dep(value_dep, self.dep(key_dep));
            self.add_assoc_dep(key_dep, self.factory.always_mangable_dep(key));
          }
          // Only a non-computed colon definition sets the prototype.
          if !node.computed
            && !node.shorthand
            && !node.method
            && node.kind == PropertyKind::Init
            && node.key.is_specific_static_name("__proto__")
          {
            let dep = self.dep((key, value, value_dep));
            object.set_prototype(if value.test_nullish() == Some(true) {
              ObjectPrototype::ImplicitOrNull
            } else {
              ObjectPrototype::Unknown(dep)
            });
            object.add_extra_dep(dep);
          } else {
            self.link_inferred_name(&node.value, key);
            let key = self.factory.computed(key, key_dep);
            let value = self.factory.computed(value, value_dep);
            object.init_property(self, node.kind, key, value, true);
          }
        }
        ObjectPropertyKind::SpreadProperty(node) => {
          let argument = self.exec_expression(&node.argument);
          object.init_spread(self, AstKind2::SpreadElement(node), argument);
        }
      }
    }

    // No caller can see the literal before its initializers finish.
    // A possible exit during evaluation cannot skip a later write to it.
    object.cf_scope = self.current_cf_scope_ver();
    object.into()
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_object_expression(
    &self,
    node: &'a ObjectExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let ObjectExpression { span, properties } = node;

    // An anonymous class can observe its property name in a static initializer.
    // Extracting that effect into a standalone expression would lose the name.
    if need_val
      || properties.iter().any(|property| {
        let ObjectPropertyKind::ObjectProperty(property) = property else { return false };
        let Expression::ClassExpression(class) = property.value.without_parentheses() else {
          return false;
        };
        class.id.is_none() && self.is_included(AstKind2::ClassConstructor(class))
      })
    {
      let mut transformed_properties = self.ast.vec();
      for property in properties {
        transformed_properties.push(match property {
          ObjectPropertyKind::ObjectProperty(node) => {
            let ObjectProperty { span, key, kind, value, method, computed, .. } = node.as_ref();

            let value_span = value.span();

            let need_value = self.is_included(AstKind2::ObjectProperty(node));
            let need_key = need_value || self.is_included(AstKind2::ObjectPropertyKey(node));

            // A setter without a getter reads as undefined. A numeric
            // placeholder would also overwrite a paired accessor.
            let keep_accessor = need_key && *kind != PropertyKind::Init;
            let mut transformed = self.transform_initializer(value, need_value || keep_accessor);
            if *kind == PropertyKind::Set
              && let Some(Expression::FunctionExpression(setter)) = &mut transformed
              && let Expression::FunctionExpression(original) = value
            {
              self.patch_method_definition_params(original, setter);
            }

            let Some(mut key) = self.transform_property_key(key, need_key || transformed.is_some())
            else {
              continue;
            };
            // Expanding { __proto__ } into a colon definition would lose
            // the own property and could introduce a second prototype setter.
            let proto_shorthand = node.shorthand && key.is_specific_id("__proto__");
            if proto_shorthand {
              key = self.ast.expression_string_literal(key.span(), "__proto__", None).into();
            }
            self.ast.object_property_kind_object_property(
              *span,
              *kind,
              key,
              transformed.unwrap_or_else(|| self.build_unused_expression(value_span)),
              *method,
              false,
              *computed || proto_shorthand,
            )
          }
          ObjectPropertyKind::SpreadProperty(node) => {
            let SpreadElement { span, argument } = node.as_ref();

            let included = self.is_included(AstKind2::SpreadElement(node));

            let argument = self.transform_expression(argument, included);

            if let Some(argument) = argument {
              self.ast.object_property_kind_spread_property(
                *span,
                if included {
                  argument
                } else {
                  build_effect!(
                    &self.ast,
                    *span,
                    Some(argument);
                    self.ast.expression_object(SPAN, self.ast.vec())
                  )
                },
              )
            } else {
              continue;
            }
          }
        });
      }
      Some(self.ast.expression_object(*span, transformed_properties))
    } else {
      let mut effects = vec![];
      for property in properties {
        match property {
          ObjectPropertyKind::ObjectProperty(node) => {
            let ObjectProperty { key, value, .. } = node.as_ref();

            if let Some(key) = self.transform_property_key(key, false)
              && let Ok(key) = key.try_into()
            {
              effects.push(key);
            }
            if let Some(value) = self.transform_expression(value, false) {
              effects.push(value);
            }
          }
          ObjectPropertyKind::SpreadProperty(node) => {
            let SpreadElement { span, argument } = node.as_ref();

            let need_spread = self.is_included(AstKind2::SpreadElement(node));
            if let Some(argument) = self.transform_expression(argument, need_spread) {
              effects.push(if need_spread {
                self.build_object_spread_effect(*span, argument)
              } else {
                argument
              });
            }
          }
        }
      }
      build_effect!(&self.ast, *span, effects)
    }
  }
}
