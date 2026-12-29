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
    let has_literal_candidates = if let Some(sources) = specifier.get_literals(self) {
      for source in &sources {
        if let LiteralValue::String(name, _) = source {
          self.queue_dynamic_import(**name);
        }
      }
      true
    } else {
      false
    };
    if let Expression::Identifier(identifier) = &node.source
      && let Some(symbol) =
        self.semantic().scoping().get_reference(identifier.reference_id()).symbol_id()
    {
      for name in self.dynamic_import_target_literals(self.current_module, symbol) {
        self.queue_dynamic_import(name);
      }
    }
    // When a template has an unknown interpolation, a finite VFS can still
    // resolve the candidates matching its fixed prefix and suffix. Keep the
    // original expression in output; this only extends the analysis graph.
    if !has_literal_candidates
      && let Expression::TemplateLiteral(template) = &node.source
      && template.quasis.len() == template.expressions.len() + 1
      && template.quasis.iter().all(|quasi| !quasi.lone_surrogates)
    {
      let quasis = template
        .quasis
        .iter()
        .map(|quasi| quasi.value.cooked.unwrap().as_str())
        .collect::<Vec<_>>();
      if let Some(paths) = self.vfs.match_module_template(&self.module_info().path, &quasis) {
        for path in paths {
          self.queue_dynamic_import_path(path);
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
