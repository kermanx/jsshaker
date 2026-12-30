use oxc::ast::ast::{Expression, ReturnStatement, Statement, UnaryOperator};

use crate::{analyzer::Analyzer, ast::AstKind2, transformer::Transformer};

impl<'a> Analyzer<'a> {
  pub fn exec_return_statement(&mut self, node: &'a ReturnStatement) {
    let value =
      node.argument.as_ref().map_or(self.factory.undefined, |expr| self.exec_expression(expr));
    let dep = AstKind2::ReturnStatement(node);
    // Only defer the literal's use. Keep the expression's effects and
    // the control flow that reaches this return in the included body.
    if let Some(results) = self.call_scope().literal_returns
      && let Some(argument) = &node.argument
      && literal_result(argument)
    {
      results.push(self, dep.into());
      self.return_value(value, self.factory.no_dep);
    } else {
      self.return_value(value, dep);
    }
  }
}

fn literal_result(expr: &Expression<'_>) -> bool {
  let tail = match expr.without_parentheses() {
    Expression::SequenceExpression(s) => s.expressions.last().unwrap().without_parentheses(),
    tail => tail,
  };
  // A minified boolean is often written as !0 or !1.
  (tail.is_literal() && !matches!(tail, Expression::RegExpLiteral(_)))
    || matches!(tail, Expression::UnaryExpression(u)
      if u.operator == UnaryOperator::LogicalNot && matches!(u.argument, Expression::NumericLiteral(_)))
}

impl<'a> Transformer<'a> {
  pub fn transform_return_statement(&self, node: &'a ReturnStatement<'a>) -> Option<Statement<'a>> {
    let need_val = self.is_included(AstKind2::ReturnStatement(node));

    let ReturnStatement { span, argument } = node;

    Some(self.ast.statement_return(
      *span,
      argument.as_ref().and_then(|arg| self.transform_expression(arg, need_val)),
    ))
  }
}
