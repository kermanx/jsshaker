use oxc::{
  ast::{
    AstKind,
    ast::{
      BinaryOperator, BindingPattern, Expression, IdentifierReference, NumberBase,
      SimpleAssignmentTarget, UnaryOperator, UpdateExpression, UpdateOperator,
    },
    match_member_expression,
  },
  span::SPAN,
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, entity::Entity, transformer::Transformer, value::TypeofResult,
};

impl<'a> Analyzer<'a> {
  // A loop can widen a counter to unknown. A numeric initializer and
  // update-only writes still rule out user-defined conversion hooks.
  fn is_numeric_counter(&self, id: &IdentifierReference<'a>) -> bool {
    let semantic = self.semantic();
    let scope = semantic.scoping();
    let Some(symbol) = scope.get_reference(id.reference_id()).symbol_id() else { return false };
    let AstKind::VariableDeclarator(decl) = semantic.symbol_declaration(symbol).kind() else {
      return false;
    };
    matches!(decl.id, BindingPattern::BindingIdentifier(_))
      && matches!(decl.init, Some(Expression::NumericLiteral(_)))
      && scope.symbol_redeclarations(symbol).is_empty()
      && semantic
        .symbol_references(symbol)
        .filter(|r| r.is_write())
        .all(|r| matches!(semantic.nodes().parent_kind(r.node_id()), AstKind::UpdateExpression(_)))
  }

  // Refine only the check for coercion effects. A hoisted counter can
  // still be undefined before the initializer runs.
  pub(crate) fn coercion_operand(&self, expr: &Expression<'a>, value: Entity<'a>) -> Entity<'a> {
    if value.test_typeof() == TypeofResult::_Unknown
      && expr.get_identifier_reference().is_some_and(|id| self.is_numeric_counter(id))
    {
      self.factory.unknown_number
    } else {
      value
    }
  }

  pub fn exec_update_expression(&mut self, node: &'a UpdateExpression<'a>) -> Entity<'a> {
    let reference = self.exec_simple_assignment_reference(&node.argument);
    let value = reference.read(self);
    let target_dep = match &node.argument {
      match_member_expression!(SimpleAssignmentTarget) => {
        AstKind2::MemberExpression(node.argument.to_member_expression())
      }
      SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => AstKind2::IdentifierReference(id),
      _ => unreachable!(),
    };
    if self.config.advanced {
      // A retained update reads its operand in every execution.
      self.add_assoc_dep(target_dep, self.dep(value));
    }

    let input_type = value.test_typeof();
    let numeric_types = TypeofResult::Number | TypeofResult::BigInt;
    let number_coercible =
      TypeofResult::Number | TypeofResult::String | TypeofResult::Boolean | TypeofResult::Undefined;
    let numeric_value = if numeric_types.contains(input_type) {
      value
    } else if number_coercible.contains(input_type) || value.test_nullish() == Some(true) {
      let coerced = value.coerce_number(self);
      if coerced.test_typeof() == TypeofResult::Number {
        coerced
      } else {
        self.factory.computed_unknown_number(coerced)
      }
    } else {
      // ToNumeric may call user code even when the store and result are dead.
      if input_type.intersects(TypeofResult::Object | TypeofResult::Function | TypeofResult::Symbol)
        && !matches!(&node.argument, SimpleAssignmentTarget::AssignmentTargetIdentifier(id) if self.is_numeric_counter(id))
      {
        self.include((target_dep, value));
        self.global_effect();
      }
      self.factory.computed_union((self.factory.unknown_number, self.factory.unknown_bigint), value)
    };

    let updated_value = self.op_update(numeric_value, node.operator);
    reference.write(self, updated_value);

    let result = if node.prefix { updated_value } else { numeric_value };
    if numeric_value.test_typeof().contains(TypeofResult::BigInt) {
      // The Number-only fallback cannot represent BigInt results.
      self.factory.computed(result, target_dep)
    } else {
      result
    }
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_update_expression(
    &self,
    node: &'a UpdateExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let UpdateExpression { span, argument, operator, prefix } = node;

    let argument_write = self.transform_simple_assignment_target_write(argument, true);

    if let Some(argument_write) = argument_write {
      Some(self.ast.expression_update(*span, *operator, *prefix, argument_write))
    } else if need_val {
      let argument = self.transform_simple_assignment_target_read(argument, true).unwrap();
      let numeric_argument = self.ast.expression_unary(*span, UnaryOperator::UnaryPlus, argument);
      Some(if *prefix {
        let operator = match operator {
          UpdateOperator::Increment => BinaryOperator::Addition,
          UpdateOperator::Decrement => BinaryOperator::Subtraction,
        };
        let rhs =
          self.ast.expression_numeric_literal(SPAN, 1f64, Some("1".into()), NumberBase::Decimal);
        self.ast.expression_binary(*span, numeric_argument, operator, rhs)
      } else {
        numeric_argument
      })
    } else {
      self.transform_simple_assignment_target_read(argument, false)
    }
  }
}
