use std::collections::VecDeque;

use oxc::{
  allocator::CloneIn,
  ast::ast::{IdentifierName, MethodDefinition, Program, StringLiteral},
  span::Atom,
};
use oxc_ast_visit::{Visit, VisitMut, walk_mut};

use crate::{transformer::Transformer, utils::ast::AstKind2};

pub struct ManglerTransformer<'a> {
  transformer: Transformer<'a>,
  names: VecDeque<Atom<'a>>,
}

impl<'a> ManglerTransformer<'a> {
  pub fn transform(transformer: Transformer<'a>, program: &Program<'a>) -> Program<'a> {
    // Mangling keys use the original node addresses. Oxc's paired visitors walk
    // the original and its unchanged clone in the same order.
    let mut visitor = Self { transformer, names: VecDeque::new() };
    Visit::visit_program(&mut visitor, program);
    let mut output = program.clone_in_with_semantic_ids(visitor.transformer.allocator);
    VisitMut::visit_program(&mut visitor, &mut output);
    debug_assert!(visitor.names.is_empty());
    output
  }

  fn resolve_node(&mut self, key: AstKind2, original: Atom<'a>) {
    let mut mangler = self.transformer.mangler.borrow_mut();
    self.names.push_back(mangler.resolve_node(key).map_or(original, Atom::from));
  }
}

impl<'a> Visit<'a> for ManglerTransformer<'a> {
  fn visit_identifier_name(&mut self, node: &IdentifierName<'a>) {
    self.resolve_node(AstKind2::IdentifierName(node), node.name);
  }

  fn visit_string_literal(&mut self, node: &StringLiteral<'a>) {
    self.resolve_node(AstKind2::StringLiteral(node), node.value);
  }
}

impl<'a> VisitMut<'a> for ManglerTransformer<'a> {
  fn visit_identifier_name(&mut self, node: &mut IdentifierName<'a>) {
    node.name = self.names.pop_front().unwrap();
  }

  fn visit_string_literal(&mut self, node: &mut StringLiteral<'a>) {
    node.value = self.names.pop_front().unwrap();
  }

  fn visit_method_definition(&mut self, node: &mut MethodDefinition<'a>) {
    if node.kind.is_constructor() {
      let old_key = node.key.clone_in(self.transformer.allocator);
      walk_mut::walk_method_definition(self, node);
      node.key = old_key;
    } else {
      walk_mut::walk_method_definition(self, node);
    }
  }
}
