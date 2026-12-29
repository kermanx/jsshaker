use oxc::{allocator, ast::ast::StaticBlock};

use crate::{analyzer::Analyzer, ast::AstKind2, transformer::Transformer};

impl<'a> Analyzer<'a> {
  pub fn exec_static_block(&mut self, node: &'a StaticBlock<'a>) {
    self.exec_statement_vec(AstKind2::StaticBlock(node), &node.body);
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_static_block(
    &self,
    node: &'a StaticBlock<'a>,
  ) -> Option<allocator::Box<'a, StaticBlock<'a>>> {
    let StaticBlock { span, body, .. } = node;

    let body = self.transform_statement_vec(AstKind2::StaticBlock(node), body);

    (!body.is_empty()).then(|| self.ast.alloc_static_block(*span, body))
  }
}
