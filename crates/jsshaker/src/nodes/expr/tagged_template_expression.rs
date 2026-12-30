use oxc::{
  ast::{
    NONE,
    ast::{Expression, TaggedTemplateExpression, TemplateLiteral},
  },
  span::GetSpan,
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, build_effect, entity::Entity, transformer::Transformer,
};

impl<'a> Analyzer<'a> {
  pub fn exec_tagged_template_expression(
    &mut self,
    node: &'a TaggedTemplateExpression<'a>,
  ) -> Entity<'a> {
    let (_, tag, _, this) = match self.exec_callee(&node.tag) {
      Ok(v) => v,
      Err(v) => return v,
    };

    let mut arguments = self.factory.vec1(self.factory.unknown);

    for expr in &node.quasi.expressions {
      let value = self.exec_expression(expr);
      let dep = AstKind2::ExpressionInTaggedTemplate(expr);
      arguments.push(self.factory.computed(value, dep));
    }

    let callsite = AstKind2::TaggedTemplateExpression(node);
    let args = self.factory.arguments(arguments.into_bump_slice(), None);
    self.retain_invalid_call(callsite, tag, &args);
    let previous = std::mem::replace(&mut self.scoping.current_callsite, callsite);
    let result = tag.call(self, callsite, this, args);
    self.scoping.current_callsite = previous;
    result
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_tagged_template_expression(
    &self,
    node: &'a TaggedTemplateExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let TaggedTemplateExpression { span, tag, quasi, .. } = node;

    let need_call = need_val || self.is_included(AstKind2::TaggedTemplateExpression(node));

    let tag = self.transform_callee(tag, need_call).unwrap();

    if need_call {
      Some(self.ast.expression_tagged_template(
        *span,
        tag.unwrap(),
        NONE,
        self.transform_quasi(quasi),
      ))
    } else {
      build_effect!(
        &self.ast,
        *span,
        tag,
        quasi.expressions.iter().map(|x| self.transform_expression(x, false)).collect::<Vec<_>>()
      )
    }
  }

  fn transform_quasi(&self, node: &'a TemplateLiteral<'a>) -> TemplateLiteral<'a> {
    let TemplateLiteral { span, quasis, expressions } = node;

    let mut transformed_expressions = self.ast.vec();
    for expr in expressions {
      let expr_span = expr.span();
      let included = self.is_included(AstKind2::ExpressionInTaggedTemplate(expr));
      transformed_expressions.push(
        self
          .transform_expression(expr, included)
          .unwrap_or_else(|| self.build_unused_expression(expr_span)),
      );
    }

    self.ast.template_literal(*span, self.clone_node(quasis), transformed_expressions)
  }
}
