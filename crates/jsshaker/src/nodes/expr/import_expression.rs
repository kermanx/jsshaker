use oxc::ast::ast::{Expression, ImportExpression};

use crate::{analyzer::Analyzer, entity::Entity, transformer::Transformer, value::LiteralValue};

impl<'a> Analyzer<'a> {
  pub fn exec_import_expression(&mut self, node: &'a ImportExpression<'a>) -> Entity<'a> {
    let specifier = self.exec_expression(&node.source);
    let options = node.options.as_ref().map(|option| self.exec_expression(option));
    let specifier = specifier.coerce_string(self);

    // Loading and evaluating a module is observable even if its promise is dropped.
    self.global_effect();
    self.include((specifier, options));
    if let Some(sources) = specifier.get_literals(self) {
      for source in &sources {
        if let LiteralValue::String(name, _) = source
          && let Some(id) = self.resolve_and_parse_module(name)
        {
          self.modules.dynamic_imports.push(id);
        }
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
