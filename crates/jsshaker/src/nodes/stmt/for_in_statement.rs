use oxc::{
  ast::ast::{ForInStatement, Statement},
  span::GetSpan,
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, entity::PropertyQuery, scope::CfScopeKind,
  transformer::Transformer, value::TypeofResult,
};

impl<'a> Analyzer<'a> {
  pub fn exec_for_in_statement(&mut self, node: &'a ForInStatement<'a>) {
    let loop_node = AstKind2::ForInStatement(node);
    let right = self.exec_for_statement_right(&node.left, &node.right, loop_node);
    right.observe_property_query(self, loop_node, PropertyQuery::ForIn);
    // get_keys describes possible keys, not the order a loop observes.
    // Any string key could be seen before or after a loop-carried write.
    let (key, single) = if let Some(keys) = right.get_keys(self, true) {
      let mut strings = self.factory.vec();
      for (_, key) in keys {
        if key.test_typeof().intersects(TypeofResult::String) {
          strings.push(key);
        }
      }
      let single = strings.len() == 1;
      let Some(key) = self.factory.try_union(strings) else { return };
      (key, single)
    } else {
      (self.factory.unknown_string, false)
    };

    // A live loop can observe mutations, including deletion of a later key.
    let dep = self.dep((right, right.get_shallow_dep(self.factory), loop_node));
    self.push_cf_scope_with_deps(CfScopeKind::LoopBreak, self.factory.vec1(dep), false);
    let iteration = move |analyzer: &mut Analyzer<'a>| {
      analyzer.push_cf_scope_with_deps(
        CfScopeKind::LoopContinue,
        analyzer.factory.vec1(analyzer.factory.always_mangable_dep(key)),
        true,
      );
      analyzer.exec_for_statement_iteration(&node.left, &node.body, key);
      analyzer.pop_cf_scope();
    };
    if single {
      iteration(self);
    } else {
      self.exec_loop(iteration);
    }
    self.pop_cf_scope();
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_for_in_statement(&self, node: &'a ForInStatement<'a>) -> Option<Statement<'a>> {
    let ForInStatement { span, left, right, body, .. } = node;

    let need_loop = self.is_included(AstKind2::ForInStatement(node));

    let left_span = left.span();
    let body_span = body.span();

    let left = if need_loop { self.transform_for_statement_left(left) } else { None };
    let body = if need_loop { self.transform_statement(body) } else { None };

    if !need_loop {
      return self
        .transform_expression(right, false)
        .map(|expr| self.ast.statement_expression(*span, expr));
    }

    let right = self.transform_expression(right, true).unwrap();

    Some(self.ast.statement_for_in(
      *span,
      left.unwrap_or_else(|| self.build_unused_for_statement_left(left_span)),
      right,
      body.unwrap_or_else(|| self.ast.statement_empty(body_span)),
    ))
  }
}
