use oxc::ast::{
  NONE,
  ast::{ArrowFunctionExpression, Expression},
};

use crate::{
  analyzer::Analyzer,
  ast::{AstKind2, DeclarationKind},
  entity::Entity,
  transformer::Transformer,
  utils::CalleeNode,
  value::{cache::FnCacheTrackingData, call::FnCallInfo},
};

impl<'a> Analyzer<'a> {
  pub fn exec_arrow_function_expression(
    &mut self,
    node: &'a ArrowFunctionExpression<'a>,
  ) -> Entity<'a> {
    self.new_function(CalleeNode::ArrowFunctionExpression(node), false).0.into()
  }

  pub fn call_arrow_function_expression(
    &mut self,
    node: &'a ArrowFunctionExpression<'a>,
    info: &FnCallInfo<'a>,
  ) -> (Entity<'a>, FnCacheTrackingData<'a>) {
    let runner = move |analyzer: &mut Analyzer<'a>, info: &FnCallInfo<'a>| {
      analyzer.push_call_scope(info, node.r#async, false);

      analyzer.exec_formal_parameters(
        &node.params,
        info.args,
        DeclarationKind::ArrowFunctionParameter,
      );
      if node.expression {
        analyzer.exec_function_expression_body(&node.body);
      } else {
        analyzer.exec_function_body(node.scope_id(), &node.body);
      }

      if info.include {
        analyzer.include_return_values();
      }

      analyzer.pop_call_scope()
    };

    if !info.include && node.r#async {
      // Too complex to analyze the control flow, thus run exhaustively
      let info = *info;
      self.exec_async_or_generator_fn(move |analyzer| {
        runner(analyzer, &info).0.include(analyzer);
        analyzer.factory.never
      });
      (self.factory.unknown, FnCacheTrackingData::worst_case())
    } else {
      runner(self, info)
    }
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_arrow_function_expression(
    &self,
    node: &'a ArrowFunctionExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let ArrowFunctionExpression { span, expression, r#async, params, body, .. } = node;

    if self.is_included(AstKind2::ArrowFunctionExpression(node)) {
      let params = self.transform_formal_parameters(params);
      let body = if *expression {
        self.transform_function_expression_body(body)
      } else {
        self.transform_function_body(node.scope_id.get().unwrap(), body)
      };

      Some(self.ast.expression_arrow_function(
        *span,
        *expression,
        *r#async,
        NONE,
        params,
        NONE,
        body,
      ))
    } else if need_val {
      Some(self.ast.expression_arrow_function(
        *span,
        true,
        false,
        NONE,
        self.transform_uncalled_formal_parameters(params),
        NONE,
        self.ast.function_body(
          body.span,
          self.ast.vec(),
          self.ast.vec1(
            self.ast.statement_expression(body.span, self.build_unused_expression(body.span)),
          ),
        ),
      ))
    } else {
      None
    }
  }
}
