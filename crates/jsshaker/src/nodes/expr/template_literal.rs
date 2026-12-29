use oxc::ast::ast::{Expression, TemplateLiteral};

use crate::{analyzer::Analyzer, build_effect, entity::Entity, transformer::Transformer};

impl<'a> Analyzer<'a> {
  pub fn exec_template_literal(&mut self, node: &'a TemplateLiteral<'a>) -> Entity<'a> {
    let factory = self.factory;
    let mut values = node.quasis.iter().map(|quasi| {
      if quasi.lone_surrogates {
        factory.unknown_string
      } else {
        factory.unmangable_string(quasi.value.cooked.as_ref().unwrap())
      }
    });
    let mut result = values.next().unwrap();
    for (expression, quasi) in node.expressions.iter().zip(values) {
      let expression = self.exec_expression(expression);
      result = self.op_add(result, expression);
      result = self.op_add(result, quasi);
    }
    result
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_template_literal(
    &self,
    node: &'a TemplateLiteral<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let TemplateLiteral { span, expressions, quasis } = node;
    if need_val {
      if expressions.is_empty() {
        let quasi = &quasis[0];
        Some(self.ast.expression_string_literal_with_lone_surrogates(
          *span,
          quasi.value.cooked.unwrap(),
          None,
          quasi.lone_surrogates,
        ))
      } else {
        let transformed_exprs = self.ast.vec_from_iter(
          expressions.iter().map(|expr| self.transform_expression(expr, true).unwrap()),
        );
        let quasis = self.clone_node(quasis);
        Some(self.ast.expression_template_literal(*span, quasis, transformed_exprs))
      }
    } else {
      build_effect!(
        &self.ast,
        *span,
        expressions.into_iter().map(|x| self.transform_expression(x, false)).collect::<Vec<_>>()
      )
    }
  }
}
