use oxc::ast::ast::{BinaryExpression, BinaryOperator, Expression};

use crate::{
  analyzer::Analyzer,
  ast::AstKind2,
  build_effect,
  entity::{Entity, PropertyQuery},
  transformer::Transformer,
};

impl<'a> Analyzer<'a> {
  pub fn exec_binary_expression(&mut self, node: &'a BinaryExpression<'a>) -> Entity<'a> {
    let lhs = self.exec_expression(&node.left);
    let rhs = self.exec_expression(&node.right);

    if node.operator == BinaryOperator::Instanceof {
      // Looking up or calling @@hasInstance can have effects, and the hook
      // can inspect or override the result for any LHS value.
      self.include(AstKind2::BinaryExpression(node));
      lhs.include(self);
      rhs.include(self);
      self.global_effect();
    }

    if node.operator == BinaryOperator::In {
      rhs.observe_property_query(self, (AstKind2::BinaryExpression(node), lhs), PropertyQuery::In);
    }
    self.op_binary(node.operator, lhs, rhs)
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_binary_expression(
    &self,
    node: &'a BinaryExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let BinaryExpression { span, operator, left, right } = node;

    let need_val = need_val
      || (matches!(*operator, BinaryOperator::In | BinaryOperator::Instanceof)
        && self.is_included(AstKind2::BinaryExpression(node)));
    let left = self.transform_expression(left, need_val);
    let right = self.transform_expression(right, need_val);

    if need_val {
      Some(self.ast.expression_binary(*span, left.unwrap(), *operator, right.unwrap()))
    } else {
      build_effect!(self.ast, *span, left, right)
    }
  }
}
