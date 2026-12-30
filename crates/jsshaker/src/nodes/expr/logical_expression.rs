use oxc::ast::ast::{Expression, LogicalExpression, LogicalOperator};

use crate::{
  analyzer::Analyzer, ast::AstKind2, build_effect, entity::Entity, transformer::Transformer,
};

impl<'a> Analyzer<'a> {
  pub fn exec_logical_expression(&mut self, node: &'a LogicalExpression<'a>) -> Entity<'a> {
    let left = self.exec_expression(&node.left);
    let left_prim = left.coerce_primitive(self);

    let (maybe_left, maybe_right) = match &node.operator {
      LogicalOperator::And => match left_prim.test_truthy() {
        Some(true) => (false, true),
        Some(false) => (true, false),
        None => (true, true),
      },
      LogicalOperator::Or => match left_prim.test_truthy() {
        Some(true) => (true, false),
        Some(false) => (false, true),
        None => (true, true),
      },
      LogicalOperator::Coalesce => match left_prim.test_nullish() {
        Some(true) => (false, true),
        Some(false) => (true, false),
        None => (true, true),
      },
    };

    let forward_left = |analyzer: &mut Analyzer<'a>| {
      analyzer.forward_logical_left_val(
        AstKind2::LogicalExpressionLeft(node),
        left,
        left_prim,
        maybe_left,
        maybe_right,
      )
    };

    let exec_right = |analyzer: &mut Analyzer<'a>| {
      let conditional_dep = analyzer.push_logical_right_cf_scope(
        AstKind2::LogicalExpressionLeft(node),
        left_prim,
        maybe_left,
        maybe_right,
      );

      let val = analyzer.factory.computed(analyzer.exec_expression(&node.right), conditional_dep);

      analyzer.pop_cf_scope();

      val
    };

    let value = match (maybe_left, maybe_right) {
      (false, true) => exec_right(self),
      (true, false) => forward_left(self),
      (true, true) => {
        let left = forward_left(self);
        let right = exec_right(self);
        self.factory.logical_result(left, right, node.operator)
      }
      (false, false) => unreachable!("Logical expression should have at least one possible branch"),
    };
    self.join_conditional_value(AstKind2::LogicalExpressionLeft(node), value)
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_logical_expression(
    &self,
    node: &'a LogicalExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let LogicalExpression { span, left, operator, right } = node;

    let (need_left_test_val, maybe_left, maybe_right) =
      self.get_conditional_result(AstKind2::LogicalExpressionLeft(node), false);

    let need_left_val = (need_val && maybe_left) || need_left_test_val;
    let left = self.transform_expression(left, need_left_val);
    let right = maybe_right.then(|| self.transform_expression(right, need_val)).flatten();

    if need_left_test_val {
      let left = left.unwrap();
      if let Some(right) = right {
        Some(self.ast.expression_logical(*span, left, *operator, right))
      } else {
        Some(left)
      }
    } else if need_val && left.is_none() && right.is_none() {
      Some(self.build_unused_expression(*span))
    } else {
      build_effect!(self.ast, *span, left, right)
    }
  }
}
