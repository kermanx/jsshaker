use oxc::{
  ast::{
    ast::{
      BinaryOperator, Expression, NumberBase, SimpleAssignmentTarget, UnaryOperator,
      UpdateExpression, UpdateOperator,
    },
    match_member_expression,
  },
  span::SPAN,
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, entity::Entity, transformer::Transformer, value::TypeofResult,
};

impl<'a> Analyzer<'a> {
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
      // ToNumeric can throw (for example, for Symbol) even when the write and result are unused.
      if self.config.preserve_exceptions
        && input_type
          .intersects(TypeofResult::Symbol | TypeofResult::Object | TypeofResult::Function)
      {
        self.include(target_dep);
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
