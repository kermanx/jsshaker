use oxc::ast::{
  NONE,
  ast::{ClassElement, PropertyDefinition},
};

use crate::{Analyzer, entity::Entity, transformer::Transformer, utils::ast::AstKind2};

impl<'a> Analyzer<'a> {
  pub fn exec_property_definition(&mut self, node: &'a PropertyDefinition<'a>) -> Entity<'a> {
    self.factory.computed(
      if let Some(value) = &node.value {
        self.exec_expression_with_dependency(
          value,
          node.computed.then_some(AstKind2::PropertyKey(&node.key)),
        )
      } else {
        self.factory.undefined
      },
      AstKind2::PropertyDefinition(node),
    )
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_property_definition(
    &self,
    node: &'a PropertyDefinition<'a>,
  ) -> Option<ClassElement<'a>> {
    let PropertyDefinition { r#type, span, decorators, key, value, computed, r#static, .. } = node;

    let need_prop = self.is_included(AstKind2::PropertyDefinition(node));
    let value = value.as_ref().and_then(|value| {
      self.has_super_class.borrow_mut().push(false);
      let value = self.transform_initializer(value, need_prop);
      self.has_super_class.borrow_mut().pop();
      value
    });
    let key = self.transform_property_key(key, need_prop || value.is_some())?;

    Some(self.ast.class_element_property_definition(
      *span,
      *r#type,
      self.transform_decorators(decorators),
      key,
      NONE,
      value,
      *computed,
      *r#static,
      false,
      false,
      false,
      false,
      false,
      None,
    ))
  }
}
