use oxc::ast::ast::{Expression, PrivateInExpression};

use crate::{analyzer::Analyzer, entity::Entity, transformer::Transformer};

impl<'a> Analyzer<'a> {
  pub fn exec_private_in_expression(&mut self, node: &'a PrivateInExpression<'a>) -> Entity<'a> {
    let right = self.exec_expression(&node.right);
    let key = self.exec_private_identifier(&node.left);
    self.factory.computed_unknown_boolean((key, right))
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_private_in_expression(
    &self,
    node: &'a PrivateInExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let PrivateInExpression { span, left, right } = node;

    let right = self.transform_expression(right, need_val);

    if need_val {
      Some(self.ast.expression_private_in(*span, left.clone(), right.unwrap()))
    } else {
      right
    }
  }
}
