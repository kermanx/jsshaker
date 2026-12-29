use oxc::{allocator, ast::ast::BlockStatement};

use crate::{analyzer::Analyzer, ast::AstKind2, transformer::Transformer};

impl<'a> Analyzer<'a> {
  pub fn exec_block_statement(&mut self, node: &'a BlockStatement) {
    self.exec_statement_vec(AstKind2::BlockStatement(node), &node.body);
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_block_statement(
    &self,
    node: &'a BlockStatement<'a>,
  ) -> Option<allocator::Box<'a, BlockStatement<'a>>> {
    let BlockStatement { span, body, .. } = node;

    let statements = self.transform_statement_vec(AstKind2::BlockStatement(node), body);

    if statements.is_empty() {
      None
    } else {
      Some(self.ast.alloc_block_statement(*span, statements))
    }
  }
}
