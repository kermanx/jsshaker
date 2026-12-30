use oxc::{
  ast::ast::{ForStatement, ForStatementInit, Statement, VariableDeclarationKind},
  span::GetSpan,
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, build_effect, scope::CfScopeKind, transformer::Transformer,
};

impl<'a> Analyzer<'a> {
  fn for_initializer_captures_binding(&self, node: &ForStatement<'a>) -> bool {
    let Some(ForStatementInit::VariableDeclaration(decl)) = &node.init else { return false };
    let semantic = self.semantic();
    decl.kind == VariableDeclarationKind::Let
      && semantic.scoping().get_bindings(node.scope_id()).values().any(|&symbol| {
        semantic.symbol_references(symbol).any(|reference| {
          let usage = semantic.nodes().get_node(reference.node_id());
          usage.scope_id() != node.scope_id() && decl.span.contains_inclusive(usage.span())
        })
      })
  }

  pub fn exec_for_statement(&mut self, node: &'a ForStatement<'a>) {
    let split = self.for_initializer_captures_binding(node);
    if split {
      self.push_variable_scope();
    }
    if let Some(init) = &node.init {
      match init {
        ForStatementInit::VariableDeclaration(node) => {
          self.declare_variable_declaration(node, None);
          self.init_variable_declaration(node, None);
        }
        node => {
          self.exec_expression(node.to_expression());
        }
      }
    }

    if split {
      self.enter_for_iteration();
    }
    self.exec_for_iterations(node);
    if split {
      self.pop_variable_scope();
    }
  }

  fn exec_for_iterations(&mut self, node: &'a ForStatement<'a>) {
    let dep = if let Some(test) = &node.test {
      let test = self.exec_expression(test).coerce_primitive(self);
      // Another call can retain this loop even when this call never enters it.
      self.add_assoc_dep(AstKind2::ForStatement(node), self.dep(test));
      if test.test_truthy() == Some(false) {
        return;
      }
      self.dep((AstKind2::ForStatement(node), test))
    } else {
      self.dep(AstKind2::ForStatement(node))
    };

    self.push_cf_scope_with_deps(CfScopeKind::LoopBreak, self.factory.vec1(dep), false);
    self.exec_loop(move |analyzer| {
      if analyzer.cf_scope().must_exited() {
        return;
      }

      analyzer.push_cf_scope(CfScopeKind::LoopContinue, true);
      analyzer.exec_statement(&node.body);
      if let Some(update) = &node.update {
        analyzer.exec_expression(update);
      }
      analyzer.pop_cf_scope();

      if let Some(test) = &node.test {
        let test = analyzer.exec_expression(test).coerce_primitive(analyzer);
        let dep = analyzer.dep(test);
        analyzer.add_assoc_dep(AstKind2::ForStatement(node), dep);
        analyzer.cf_scope_mut().push_dep(dep);
        let truthy = test.test_truthy();
        if truthy != Some(true) {
          analyzer.break_to_label(None, truthy.is_none());
        }
      }
    });
    self.pop_cf_scope();
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_for_statement(&self, node: &'a ForStatement<'a>) -> Option<Statement<'a>> {
    let ForStatement { span, init, test, update, body, .. } = node;

    if self.is_included(AstKind2::ForStatement(node)) {
      let init = init.as_ref().and_then(|init| match init {
        ForStatementInit::VariableDeclaration(node) => self
          .transform_variable_declaration(node, false)
          .map(ForStatementInit::VariableDeclaration),
        node => self.transform_expression(node.to_expression(), false).map(ForStatementInit::from),
      });

      let test = test.as_ref().map(|test| self.transform_expression(test, true).unwrap());

      let update = update.as_ref().and_then(|update| self.transform_expression(update, false));

      let body =
        self.transform_statement(body).unwrap_or_else(|| self.ast.statement_empty(body.span()));

      Some(self.ast.statement_for(*span, init, test, update, body))
    } else {
      let init = init.as_ref().and_then(|init| match init {
        ForStatementInit::VariableDeclaration(node) => {
          self.transform_variable_declaration(node, false).map(Statement::VariableDeclaration)
        }
        node => self
          .transform_expression(node.to_expression(), false)
          .map(|inner| self.ast.statement_expression(inner.span(), inner)),
      });

      let test = test.as_ref().and_then(|test| self.transform_expression(test, false));

      match (init, test) {
        // Even a single test runs in a different environment from a let initializer.
        (Some(Statement::VariableDeclaration(decl)), Some(test))
          if decl.kind == VariableDeclarationKind::Let =>
        {
          let once =
            build_effect!(self.ast, *span, test, self.ast.expression_boolean_literal(*span, false));
          Some(self.ast.statement_for(
            *span,
            Some(ForStatementInit::VariableDeclaration(decl)),
            once,
            None,
            self.ast.statement_empty(*span),
          ))
        }
        (Some(init), test) => {
          let mut statements = self.ast.vec_with_capacity(2);
          statements.push(init);
          if let Some(test) = test {
            statements.push(self.ast.statement_expression(test.span(), test));
          }
          Some(self.ast.statement_block(*span, statements))
        }
        (None, Some(test)) => Some(self.ast.statement_expression(test.span(), test)),
        (None, None) => None,
      }
    }
  }
}
