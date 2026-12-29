use oxc::{
  ast::{ast::AssignmentTarget, match_assignment_target_pattern, match_simple_assignment_target},
  span::GetSpan,
};

use crate::{analyzer::Analyzer, entity::Entity, transformer::Transformer};

impl<'a> Analyzer<'a> {
  pub fn exec_assignment_target_write(
    &mut self,
    node: &'a AssignmentTarget<'a>,
    value: Entity<'a>,
  ) {
    if let Some(target) = node.as_simple_assignment_target() {
      self.exec_simple_assignment_reference(target).write(self, value);
    } else {
      self.exec_assignment_target_pattern_write(node.to_assignment_target_pattern(), value);
    }
  }
}

impl<'a> Transformer<'a> {
  // (is_empty, node)
  pub fn transform_assignment_target_write(
    &self,
    node: &'a AssignmentTarget<'a>,
    need_binding: bool,
    in_rest: bool,
  ) -> (bool, Option<AssignmentTarget<'a>>) {
    let transformed = match node {
      match_simple_assignment_target!(AssignmentTarget) => self
        .transform_simple_assignment_target_write(node.to_simple_assignment_target(), true)
        .map(AssignmentTarget::from),
      match_assignment_target_pattern!(AssignmentTarget) => self
        .transform_assignment_target_pattern(node.to_assignment_target_pattern())
        .map(AssignmentTarget::from),
    };

    if need_binding && transformed.is_none() {
      let span = node.span();
      let unused = if in_rest {
        self.build_unused_assignment_target_in_rest(span)
      } else {
        self.build_unused_assignment_target(span)
      };
      (true, Some(unused))
    } else {
      (transformed.is_none(), transformed)
    }
  }
}
