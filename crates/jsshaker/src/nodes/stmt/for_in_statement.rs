use oxc::{
  ast::ast::{ForInStatement, Statement},
  span::GetSpan,
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, entity::PropertyQuery, scope::CfScopeKind,
  transformer::Transformer,
};

impl<'a> Analyzer<'a> {
  pub fn exec_for_in_statement(&mut self, node: &'a ForInStatement<'a>) {
    let right = self.exec_expression(&node.right);
    right.observe_property_query(self, AstKind2::ForInStatement(node), PropertyQuery::ForIn);

    if let Some(keys) = right.get_keys(self, true) {
      // A live iteration observes mutations, including deleting a not-yet-visited key.
      let dep = self.factory.dep((right, AstKind2::ForInStatement(node)));
      self.push_cf_scope_with_deps(CfScopeKind::LoopBreak, self.factory.vec1(dep), false);
      for (_, key) in keys {
        self.push_cf_scope_with_deps(
          CfScopeKind::LoopContinue,
          self.factory.vec1(self.factory.always_mangable_dep(key)),
          true,
        );

        self.push_variable_scope();
        self.declare_for_statement_left(&node.left);
        self.init_for_statement_left(&node.left, key);

        self.exec_statement(&node.body);

        self.pop_variable_scope();
        self.pop_cf_scope();

        if self.cf_scope().must_exited() {
          break;
        }
      }
      self.pop_cf_scope();
    } else {
      let dep = self.dep((AstKind2::ForInStatement(node), right));
      self.push_cf_scope_with_deps(CfScopeKind::LoopBreak, self.factory.vec1(dep), false);
      self.exec_loop(move |analyzer| {
        analyzer.push_cf_scope_with_deps(CfScopeKind::LoopContinue, analyzer.factory.vec(), true);

        analyzer.declare_for_statement_left(&node.left);
        analyzer.init_for_statement_left(&node.left, analyzer.factory.unknown_string);

        analyzer.exec_statement(&node.body);

        analyzer.pop_cf_scope();
      });
      self.pop_cf_scope();
    }
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_for_in_statement(&self, node: &'a ForInStatement<'a>) -> Option<Statement<'a>> {
    let ForInStatement { span, left, right, body, .. } = node;

    let need_loop = self.is_included(AstKind2::ForInStatement(node));

    let left_span = left.span();
    let body_span = body.span();

    if !need_loop {
      return self
        .transform_expression(right, false)
        .map(|expr| self.ast.statement_expression(*span, expr));
    }

    let left = self.transform_for_statement_left(left);
    let body = self.transform_statement(body);
    let right = self.transform_expression(right, true).unwrap();

    Some(self.ast.statement_for_in(
      *span,
      left.unwrap_or_else(|| self.build_unused_for_statement_left(left_span)),
      right,
      body.unwrap_or_else(|| self.ast.statement_empty(body_span)),
    ))
  }
}
