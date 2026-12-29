use oxc::ast::ast::{Expression, ForStatementLeft, Statement};

use crate::{analyzer::Analyzer, ast::AstKind2, entity::Entity, transformer::Transformer};

impl<'a> Analyzer<'a> {
  pub fn exec_for_statement_right(
    &mut self,
    left: &'a ForStatementLeft<'a>,
    right: &'a Expression<'a>,
    loop_node: AstKind2<'a>,
  ) -> Entity<'a> {
    if let ForStatementLeft::VariableDeclaration(decl) = left
      && !decl.kind.is_var()
    {
      // Closures created by the RHS keep this uninitialized environment.
      let tdz_dep = AstKind2::ForHeadTdz(right);
      self.push_variable_scope();
      self.variable_scope_mut().for_head_tdz = Some(tdz_dep.into());
      self.declare_variable_declaration(decl, None);
      let value = self.exec_expression(right);
      self.pop_variable_scope();
      if self.config.advanced {
        // Keeping the loop for one TDZ access requires the RHS at every call site.
        self.add_assoc_dep(tdz_dep, self.dep((loop_node, value)));
      }
      value
    } else {
      self.exec_expression(right)
    }
  }

  pub fn exec_for_statement_iteration(
    &mut self,
    left: &'a ForStatementLeft<'a>,
    body: &'a Statement<'a>,
    value: Entity<'a>,
  ) {
    self.push_variable_scope();
    match left {
      ForStatementLeft::VariableDeclaration(decl) => {
        self.declare_variable_declaration(decl, None);
        self.init_variable_declaration(decl, Some(value));
      }
      _ => self.exec_assignment_target_write(left.to_assignment_target(), value),
    }
    self.exec_statement(body);
    self.pop_variable_scope();
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_for_statement_left(
    &self,
    node: &'a ForStatementLeft<'a>,
  ) -> Option<ForStatementLeft<'a>> {
    match node {
      ForStatementLeft::VariableDeclaration(node) => {
        self.transform_variable_declaration(node, true).map(ForStatementLeft::VariableDeclaration)
      }
      _ => self
        .transform_assignment_target_write(node.to_assignment_target(), false, false)
        .1
        .map(ForStatementLeft::from),
    }
  }
}
