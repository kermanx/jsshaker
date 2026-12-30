use oxc::ast::ast::{Expression, ImportExpression, ImportPhase};

use crate::{
  analyzer::Analyzer, ast::AstKind2, entity::Entity, transformer::Transformer, value::LiteralValue,
};

impl<'a> Analyzer<'a> {
  pub fn exec_import_expression(&mut self, node: &'a ImportExpression<'a>) -> Entity<'a> {
    let specifier = self.exec_expression(&node.source);
    let options = node.options.as_ref().map(|option| self.exec_expression(option));
    let specifier = specifier.coerce_string(self);

    // Loading and evaluating a module is observable even if its promise is dropped.
    self.global_effect();
    self.include((specifier, options));
    if node.phase == Some(ImportPhase::Source) {
      return self.factory.unknown;
    }
    if let Some(sources) = specifier.get_literals(self) {
      for source in &sources {
        if let LiteralValue::String(name, _) = source {
          self.queue_dynamic_import(**name);
        }
      }
    } else if self.modules.dynamic_patterns.insert(AstKind2::ImportExpression(node).into()) {
      // A callback may be analyzed repeatedly. The fallback depends only on
      // syntax and the module index, so scan it at most once per import site.
      if let Expression::Identifier(identifier) = &node.source
        && let Some(symbol) =
          self.semantic().scoping().get_reference(identifier.reference_id()).symbol_id()
        && let Some(names) = self.dynamic_import_target_literals(symbol)
      {
        for name in names {
          self.queue_dynamic_import(name);
        }
      } else if let Expression::TemplateLiteral(template) = &node.source {
        let quasis = template
          .quasis
          .iter()
          .map(|q| q.value.cooked.map(|value| value.as_str()))
          .collect::<Option<Vec<_>>>();
        self.queue_dynamic_candidates(quasis.as_deref().unwrap_or_default());
      } else {
        self.queue_dynamic_candidates(&[]);
      }
    }
    self.factory.unknown
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_import_expression(&self, node: &'a ImportExpression<'a>) -> Expression<'a> {
    let ImportExpression { span, source, options, phase } = node;
    self.ast.expression_import(
      *span,
      self.transform_expression(source, true).unwrap(),
      options.as_ref().map(|option| self.transform_expression(option, true).unwrap()),
      *phase,
    )
  }
}
