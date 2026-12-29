use oxc::ast::{
  ast::{Expression, IdentifierReference, SimpleAssignmentTarget},
  match_member_expression,
};

use crate::{
  analyzer::Analyzer, entity::Entity, nodes::expr::MemberExpressionReference,
  transformer::Transformer,
};

#[derive(Clone, Copy)]
pub enum SimpleAssignmentReference<'a> {
  Identifier(&'a IdentifierReference<'a>),
  Member(MemberExpressionReference<'a>),
}

impl<'a> SimpleAssignmentReference<'a> {
  pub fn read(self, analyzer: &mut Analyzer<'a>) -> Entity<'a> {
    match self {
      Self::Identifier(node) => analyzer.exec_identifier_reference_read(node),
      Self::Member(reference) => reference.read(analyzer),
    }
  }

  pub fn write(self, analyzer: &mut Analyzer<'a>, value: Entity<'a>) {
    match self {
      Self::Identifier(node) => analyzer.exec_identifier_reference_write(node, value),
      Self::Member(reference) => reference.write(analyzer, value),
    }
  }
}

impl<'a> Analyzer<'a> {
  pub fn exec_simple_assignment_reference(
    &mut self,
    node: &'a SimpleAssignmentTarget<'a>,
  ) -> SimpleAssignmentReference<'a> {
    match node {
      match_member_expression!(SimpleAssignmentTarget) => SimpleAssignmentReference::Member(
        self.exec_member_expression_reference(node.to_member_expression()),
      ),
      SimpleAssignmentTarget::AssignmentTargetIdentifier(node) => {
        SimpleAssignmentReference::Identifier(node)
      }
      _ => unreachable!(),
    }
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_simple_assignment_target_read(
    &self,
    node: &'a SimpleAssignmentTarget<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    match node {
      match_member_expression!(SimpleAssignmentTarget) => {
        self.transform_member_expression_read(node.to_member_expression(), need_val)
      }
      SimpleAssignmentTarget::AssignmentTargetIdentifier(node) => {
        self.transform_identifier_reference_read(node, need_val).map(Expression::Identifier)
      }
      _ => unreachable!(),
    }
  }

  pub fn transform_simple_assignment_reference_effect(
    &self,
    node: &'a SimpleAssignmentTarget<'a>,
  ) -> Option<Expression<'a>> {
    node.as_member_expression().and_then(|node| self.transform_member_reference_effect(node))
  }

  pub fn transform_simple_assignment_target_write(
    &self,
    node: &'a SimpleAssignmentTarget<'a>,
    keep_reference_effects: bool,
  ) -> Option<SimpleAssignmentTarget<'a>> {
    match node {
      match_member_expression!(SimpleAssignmentTarget) => self
        .transform_member_expression_write(node.to_member_expression(), keep_reference_effects)
        .map(SimpleAssignmentTarget::from),
      SimpleAssignmentTarget::AssignmentTargetIdentifier(node) => self
        .transform_identifier_reference_write(node)
        .map(SimpleAssignmentTarget::AssignmentTargetIdentifier),
      _ => unreachable!(),
    }
  }
}
