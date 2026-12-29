use oxc::{
  ast::ast::{DoWhileStatement, NumberBase, Statement},
  span::GetSpan,
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, build_effect, scope::CfScopeKind, transformer::Transformer,
};

impl<'a> Analyzer<'a> {
  pub fn exec_do_while_statement(&mut self, node: &'a DoWhileStatement<'a>) {
    self.push_cf_scope(CfScopeKind::LoopBreak, false);

    // Execute the first round.
    self.push_cf_scope(CfScopeKind::LoopContinue, false);
    self.exec_statement(&node.body);
    self.pop_cf_scope();

    if self.cf_scope().must_exited() {
      self.pop_cf_scope();
      return;
    }

    let test = self.exec_expression(&node.test).coerce_primitive(self);
    let need_loop = test.test_truthy() != Some(false);
    let data = self.data.do_while.entry(AstKind2::DoWhileStatement(node).into()).or_default();
    data.need_test = true;
    data.need_loop |= need_loop;

    // The rest is the same as while statement.
    if !need_loop {
      self.add_assoc_dep(AstKind2::DoWhileStatement(node), self.dep(test));
      self.pop_cf_scope();
      return;
    }
    self.include_atom(AstKind2::DoWhileStatement(node));
    test.include(self);

    self.exec_loop(move |analyzer| {
      analyzer.push_cf_scope(CfScopeKind::LoopContinue, true);

      analyzer.exec_statement(&node.body);
      analyzer.exec_expression(&node.test).coerce_primitive(analyzer).include(analyzer);

      analyzer.pop_cf_scope();
    });

    self.pop_cf_scope();
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_do_while_statement(
    &self,
    node: &'a DoWhileStatement<'a>,
  ) -> Option<Statement<'a>> {
    let key = AstKind2::DoWhileStatement(node).into();
    let data = self.data.do_while.get(&key).copied().unwrap_or_default();

    let DoWhileStatement { span, test, body } = node;
    let body_span = body.span();
    let test_span = test.span();

    let body = self.transform_statement(body);

    // if !data.need_test {
    //   body
    // } else {
    // FIXME: Temporarily added `body.is_none()` because can't handle break/continue
    if !data.need_loop && body.is_none() {
      // match (body, test) {
      //   (Some(body), Some(test)) => {
      //     let mut statements = self.ast.vec();
      //     statements.push(body);
      //     statements.push(self.ast.statement_expression(*span, test));
      //     Some(self.ast.statement_block(*span, statements))
      //   }
      //   (None, Some(test)) => Some(self.ast.statement_expression(*span, test)),
      //   (Some(body), None) => Some(body),
      //   (None, None) => None,
      // }
      let test = data.need_test.then(|| self.transform_expression(test, false)).flatten();
      test.map(|test| self.ast.statement_expression(*span, test))
    } else {
      Some(self.ast.statement_do_while(
        *span,
        body.unwrap_or_else(|| self.ast.statement_empty(body_span)),
        if !data.need_test {
          self.ast.expression_numeric_literal(
            test.span(),
            0.0,
            Some("0".into()),
            NumberBase::Decimal,
          )
        } else if data.need_loop {
          self.transform_expression(test, true).unwrap()
        } else {
          build_effect!(
            self.ast,
            test_span,
            self.transform_expression(test, false);
            self.build_unused_expression(test_span)
          )
        },
      ))
    }
    // }
  }
}
