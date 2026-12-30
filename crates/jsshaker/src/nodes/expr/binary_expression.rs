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

    let dep = AstKind2::BinaryExpression(node);
    let op = node.operator;
    if op == BinaryOperator::In {
      rhs.observe_property_query(self, (dep, lhs), PropertyQuery::In);
    }
    let value = self.op_binary(op, lhs, rhs);
    if matches!(
      op,
      BinaryOperator::In | BinaryOperator::StrictEquality | BinaryOperator::StrictInequality
    ) {
      return value;
    }

    if op == BinaryOperator::Instanceof
      || self.binary_coercion_has_effects(
        op,
        self.coercion_operand(&node.left, lhs),
        self.coercion_operand(&node.right, rhs),
      )
    {
      self.include((dep, lhs, rhs));
      self.global_effect();
    } else if self.config.advanced {
      // Another call can keep the operator. Dropping a safe argument may
      // turn 1n / x into 1n / undefined in the shared body.
      self.add_callsite_value_dep(dep, value);
      return self.factory.computed(value, dep);
    }
    value
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_binary_expression(
    &self,
    node: &'a BinaryExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let BinaryExpression { span, operator, left, right } = node;

    let need_val = need_val || self.is_included(AstKind2::BinaryExpression(node));
    let left = self.transform_expression(left, need_val);
    let right = self.transform_expression(right, need_val);

    if need_val {
      Some(self.ast.expression_binary(*span, left.unwrap(), *operator, right.unwrap()))
    } else {
      build_effect!(self.ast, *span, left, right)
    }
  }
}
