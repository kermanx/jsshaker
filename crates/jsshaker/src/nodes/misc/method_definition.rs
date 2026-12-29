use oxc::{
  ast::{
    NONE,
    ast::{
      ClassElement, Function, MethodDefinition, MethodDefinitionKind, PropertyDefinitionType,
      PropertyKey,
    },
  },
  span::GetSpan,
};

use crate::{ast::AstKind2, transformer::Transformer};

impl<'a> Transformer<'a> {
  pub fn transform_method_definition(
    &self,
    node: &'a MethodDefinition<'a>,
    has_super_class: bool,
  ) -> Option<ClassElement<'a>> {
    let MethodDefinition {
      r#type,
      span,
      decorators,
      key,
      value,
      kind,
      computed,
      r#static,
      r#override,
      optional,
      accessibility,
    } = node;

    self.has_super_class.borrow_mut().push(node.kind.is_constructor() && has_super_class);
    // Keep an observed private brand as a method. A field would conflict
    // with the other half of a retained getter/setter pair.
    let need_brand = matches!(key, PropertyKey::PrivateIdentifier(id) if self.is_included(AstKind2::PrivateIdentifier(id)));
    let value = self.transform_function(value, need_brand);
    self.has_super_class.borrow_mut().pop();

    if let Some(mut transformed_value) = value {
      let key = if node.kind.is_constructor() {
        self.clone_node(key)
      } else {
        self.transform_property_key(key, true).unwrap()
      };

      if *kind == MethodDefinitionKind::Set {
        self.patch_method_definition_params(&node.value, &mut transformed_value);
      }

      Some(self.ast.class_element_method_definition(
        *span,
        *r#type,
        self.transform_decorators(decorators),
        key,
        transformed_value,
        *kind,
        *computed,
        *r#static,
        *r#override,
        *optional,
        *accessibility,
      ))
    } else {
      let key = self.transform_property_key(key, false);
      key.map(|key| {
        self.ast.class_element_property_definition(
          *span,
          PropertyDefinitionType::PropertyDefinition,
          self.ast.vec(),
          key,
          NONE,
          None,
          true,
          *r#static,
          false,
          false,
          false,
          false,
          false,
          None,
        )
      })
    }
  }

  /// It is possible that `set a(param) {}` has been optimized to `set a() {}`.
  /// This function patches the parameter list if it is empty.
  pub fn patch_method_definition_params(
    &self,
    original_node: &'a Function<'a>,
    transformed_node: &mut Function<'a>,
  ) {
    if !transformed_node.params.has_parameter() {
      let span = original_node.span;
      let original_param = &original_node.params.items[0];
      transformed_node.params.items.push(self.ast.formal_parameter(
        span,
        self.ast.vec(),
        self.build_unused_binding_pattern(span),
        NONE,
        if self.preserve_arity(&original_node.params)
          && let Some(initializer) = &original_param.initializer
        {
          Some(self.build_unused_expression(initializer.span()))
        } else {
          None
        },
        false,
        None,
        false,
        false,
      ));
    }
  }
}
