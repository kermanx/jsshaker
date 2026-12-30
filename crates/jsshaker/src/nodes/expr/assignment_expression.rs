use oxc::ast::ast::{AssignmentExpression, AssignmentOperator, Expression, SimpleAssignmentTarget};

use crate::{
  analyzer::Analyzer, ast::AstKind2, build_effect, entity::Entity, transformer::Transformer,
  value::TypeofResult,
};

impl<'a> Analyzer<'a> {
  pub fn exec_assignment_expression(&mut self, node: &'a AssignmentExpression<'a>) -> Entity<'a> {
    let Some(target) = node.left.as_simple_assignment_target() else {
      let rhs = self.exec_expression(&node.right);
      self.exec_assignment_target_pattern_write(node.left.to_assignment_target_pattern(), rhs);
      return rhs;
    };

    // The result of (x = () => {}) can escape even if x is never read.
    if (node.operator == AssignmentOperator::Assign || node.operator.is_logical())
      && let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target
      && node.right.is_anonymous_function_definition()
      && let Some(symbol) = self.semantic().scoping().get_reference(id.reference_id()).symbol_id()
    {
      let decl = self
        .scoping
        .variable
        .iter_rev()
        .find_map(|scope| scope.variables.get(&symbol).map(|var| var.borrow().decl_node));
      self.link_inferred_name(&node.right, (AstKind2::IdentifierReference(id), decl));
    }
    let reference = self.exec_simple_assignment_reference(target);
    let keep_operand_deps = |analyzer: &mut Analyzer<'a>, value: Entity<'a>| {
      if let Some(member) = target.as_member_expression() {
        // An emitted member assignment still evaluates its operands if the write is unused.
        analyzer.add_assoc_dep(
          AstKind2::MemberExpression(member),
          value.get_shallow_dep(analyzer.factory),
        );
      }
    };

    if node.operator == AssignmentOperator::Assign {
      let rhs = self.exec_expression(&node.right);
      keep_operand_deps(self, rhs);
      reference.write(self, rhs);
      rhs
    } else if node.operator.is_logical() {
      let left = reference.read(self);
      let left_prim = left.coerce_primitive(self);

      let (maybe_left, maybe_right) = match &node.operator {
        AssignmentOperator::LogicalAnd => match left_prim.test_truthy() {
          Some(true) => (false, true),
          Some(false) => (true, false),
          None => (true, true),
        },
        AssignmentOperator::LogicalOr => match left_prim.test_truthy() {
          Some(true) => (true, false),
          Some(false) => (false, true),
          None => (true, true),
        },
        AssignmentOperator::LogicalNullish => match left_prim.test_nullish() {
          Some(true) => (false, true),
          Some(false) => (true, false),
          None => (true, true),
        },
        _ => unreachable!(),
      };

      let forward_left = |analyzer: &mut Analyzer<'a>| {
        analyzer.forward_logical_left_val(
          AstKind2::LogicalAssignmentExpressionLeft(node),
          left,
          left_prim,
          maybe_left,
          maybe_right,
        )
      };
      let exec_right = |analyzer: &mut Analyzer<'a>| {
        let conditional_dep = analyzer.push_logical_right_cf_scope(
          AstKind2::LogicalAssignmentExpressionLeft(node),
          left_prim,
          maybe_left,
          maybe_right,
        );

        let val = analyzer.factory.computed(analyzer.exec_expression(&node.right), conditional_dep);
        keep_operand_deps(analyzer, val);
        // An emitted logical assignment must still read and test its target.
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target {
          analyzer.add_assoc_dep(
            AstKind2::IdentifierReference(id),
            left.get_shallow_dep(analyzer.factory),
          );
        } else {
          keep_operand_deps(analyzer, left);
        }
        analyzer.push_dependent_cf_scope(left);
        reference.write(analyzer, val);
        analyzer.pop_cf_scope();
        analyzer.pop_cf_scope();

        val
      };

      match (maybe_left, maybe_right) {
        (false, true) => exec_right(self),
        (true, false) => forward_left(self),
        (true, true) => {
          let left = forward_left(self);
          let right = exec_right(self);
          self.factory.logical_result(left, right, node.operator.to_logical_operator().unwrap())
        }
        (false, false) => unreachable!(),
      }
    } else {
      let lhs = reference.read(self);
      let rhs = self.exec_expression(&node.right);
      let value = self.op_binary(node.operator.to_binary_operator().unwrap(), lhs, rhs);
      // The conversion itself may call user code even when the store is dead.
      let dep = AstKind2::AssignmentExpression(node);
      let types = lhs.test_typeof() | rhs.test_typeof();
      if types.intersects(TypeofResult::Object | TypeofResult::Function)
        || (self.config.preserve_exceptions
          && types.intersects(TypeofResult::BigInt | TypeofResult::Symbol))
      {
        self.include((dep, lhs, rhs));
        self.global_effect();
      } else if self.config.advanced {
        // Another call can retain the operator in this shared body.
        self.add_callsite_value_dep(dep, value);
      }
      keep_operand_deps(self, value);
      reference.write(self, value);
      value
    }
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_assignment_expression(
    &self,
    node: &'a AssignmentExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let AssignmentExpression { span, operator, left, right } = node;

    let Some(left) = left.as_simple_assignment_target() else {
      let left = self.transform_assignment_target_pattern(left.to_assignment_target_pattern());
      let right = self.transform_expression(right, need_val || left.is_some());
      return if let Some(left) = left {
        Some(self.ast.expression_assignment(*span, *operator, left.into(), right.unwrap()))
      } else {
        right
      };
    };

    let (need_left_test, maybe_left, maybe_right) = if operator.is_logical() {
      self.get_conditional_result(AstKind2::LogicalAssignmentExpressionLeft(node), !need_val)
    } else {
      (false, false, true)
    };

    if maybe_right && let Some(left) = self.transform_simple_assignment_target_write(left, false) {
      let right = if (*operator == AssignmentOperator::Assign || operator.is_logical())
        && matches!(left, SimpleAssignmentTarget::AssignmentTargetIdentifier(_))
      {
        self.transform_initializer(right, true)
      } else {
        self.transform_expression(right, true)
      }
      .unwrap();
      return Some(self.ast.expression_assignment(*span, *operator, left.into(), right));
    }

    let need_val = need_val || self.is_included(AstKind2::AssignmentExpression(node));
    let right = maybe_right.then(|| self.transform_expression(right, need_val)).flatten();
    if *operator == AssignmentOperator::Assign {
      let left = self.transform_simple_assignment_reference_effect(left);
      build_effect!(self.ast, *span, left, right)
    } else if let Some(operator) = operator.to_logical_operator() {
      let left = self
        .transform_simple_assignment_target_read(left, need_left_test || (need_val && maybe_left));
      if need_left_test && let Some(right) = right {
        Some(self.ast.expression_logical(*span, left.unwrap(), operator, right))
      } else {
        build_effect!(self.ast, *span, left, right)
      }
    } else {
      let left = self.transform_simple_assignment_target_read(left, need_val);
      if need_val {
        Some(self.ast.expression_binary(
          *span,
          left.unwrap(),
          operator.to_binary_operator().unwrap(),
          right.unwrap(),
        ))
      } else {
        build_effect!(self.ast, *span, left, right)
      }
    }
  }
}
