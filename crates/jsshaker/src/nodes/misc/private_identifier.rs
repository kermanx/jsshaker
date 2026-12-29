use oxc::ast::ast::PrivateIdentifier;

use crate::{analyzer::Analyzer, ast::AstKind2, entity::Entity, transformer::Transformer};

impl<'a> Analyzer<'a> {
  pub fn exec_private_identifier(&mut self, node: &'a PrivateIdentifier<'a>) -> Entity<'a> {
    self
      .scoping
      .variable
      .iter_rev()
      .filter_map(|scope| scope.private_names)
      .find_map(|names| names.get(node.name.as_str()))
      .copied()
      .unwrap_or(self.factory.unknown)
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_private_identifier(
    &self,
    node: &'a PrivateIdentifier<'a>,
    need_val: bool,
  ) -> Option<PrivateIdentifier<'a>> {
    if need_val || self.is_included(AstKind2::PrivateIdentifier(node)) {
      Some(node.clone())
    } else {
      None
    }
  }
}
