use oxc::{
  allocator,
  ast::{
    ast::{ChainElement, Expression, MemberExpression, UnaryExpression, UnaryOperator},
    match_member_expression,
  },
  span::{SPAN, Span},
};
use oxc_ecmascript::ToInt32;

use crate::{
  analyzer::Analyzer,
  ast::AstKind2,
  build_effect,
  entity::Entity,
  transformer::Transformer,
  value::{LiteralValue, TypeofResult},
};

impl<'a> Analyzer<'a> {
  pub fn exec_unary_expression(&mut self, node: &'a UnaryExpression) -> Entity<'a> {
    if node.operator == UnaryOperator::Delete {
      return self.exec_delete_expression(node);
    }

    let argument = self.exec_expression(&node.argument);

    match &node.operator {
      UnaryOperator::UnaryNegation => {
        self.factory.computed(
          if let Some(num) = argument.get_literal(self).and_then(|lit| lit.to_number()) {
            self.factory.number(-num.0)
          } else {
            // Maybe number or bigint
            self.factory.unknown_primitive
          },
          argument,
        )
      }
      UnaryOperator::UnaryPlus => argument.coerce_number(self),
      UnaryOperator::LogicalNot => {
        let argument = argument.coerce_primitive(self);
        self.factory.computed(
          match argument.test_truthy() {
            Some(value) => self.factory.boolean(!value),
            None => self.factory.unknown_boolean,
          },
          argument,
        )
      }
      UnaryOperator::BitwiseNot => self.factory.computed(
        if let Some(literals) = argument.coerce_number(self).get_literals(self) {
          self.factory.union(allocator::Vec::from_iter_in(
            literals.into_iter().map(|lit| match lit {
              LiteralValue::Number(num) => {
                let num = !num.0.to_int_32();
                self.factory.number(num as f64)
              }
              _ => self.factory.unknown_primitive,
            }),
            self.allocator,
          ))
        } else {
          self.factory.computed_unknown_primitive(argument)
        },
        argument,
      ),
      UnaryOperator::Typeof => self.factory.computed(
        argument.test_typeof().to_entity(self.factory),
        argument.get_shallow_dep(self.factory),
      ),
      UnaryOperator::Void => self.factory.undefined,
      UnaryOperator::Delete => unreachable!(),
    }
  }

  fn exec_delete_expression(&mut self, node: &'a UnaryExpression<'a>) -> Entity<'a> {
    let dep = AstKind2::UnaryExpression(node);
    if let Some((member, _)) = get_delete_member(&node.argument) {
      let Ok((scope_count, object, undefined)) =
        self.exec_member_expression_object_in_chain(member)
      else {
        return self.factory.r#true;
      };

      match member {
        MemberExpression::ComputedMemberExpression(member) => {
          // Keep the optional chain around a key whose evaluation has effects.
          let guard = undefined.map(|_| (dep, object.get_shallow_dep(self.factory)));
          let key = self.exec_expression_with_dependency(&member.expression, guard);
          if object.test_nullish() != Some(true)
            && key.test_typeof().intersects(TypeofResult::Object | TypeofResult::Function)
          {
            // Converting an object key can invoke user code.
            self.include((dep, object.get_shallow_dep(self.factory), key));
            self.global_effect();
          }
          let key = key.coerce_property_key(self);
          self.add_key_dep(key);
          object.delete_property(self, dep, key);
        }
        MemberExpression::StaticMemberExpression(member) => {
          let key = self.exec_identifier_name(&member.property);
          object.delete_property(self, dep, key);
        }
        MemberExpression::PrivateFieldExpression(_) => {
          self.add_diagnostic("SyntaxError: private fields can't be deleted");
          self.include_atom(dep);
        }
      }
      self.pop_multiple_cf_scopes(scope_count);

      if self.is_included(dep) {
        return self.factory.computed(self.factory.unknown_boolean, dep);
      }
    } else if matches!(node.argument.without_parentheses(), Expression::Identifier(_)) {
      self.add_diagnostic("SyntaxError: Delete of an unqualified identifier in strict mode");
      self.include_atom(dep);
    } else {
      self.exec_expression(&node.argument);
    }

    self.factory.r#true
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_unary_expression(
    &self,
    node: &'a UnaryExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let UnaryExpression { span, operator, argument } = node;

    if *operator == UnaryOperator::Delete {
      return self.transform_delete_expression(node, need_val);
    }

    let transformed_argument =
      self.transform_expression(argument, need_val && *operator != UnaryOperator::Void);

    match operator {
      UnaryOperator::UnaryNegation
      // FIXME: UnaryPlus can be removed if we have a number entity
      | UnaryOperator::UnaryPlus
      | UnaryOperator::LogicalNot
      | UnaryOperator::BitwiseNot
      | UnaryOperator::Typeof => {
        // `typeof unBoundIdentifier` does not throw a ReferenceError, but directly accessing `unBoundIdentifier` does. Thus we need to preserve the typeof operator.
        let should_preserve_typeof = transformed_argument.is_some() && *operator == UnaryOperator::Typeof && is_wrapped_identifier_reference(argument);

        if need_val || should_preserve_typeof {
          Some(self.ast.expression_unary(*span, *operator, transformed_argument.unwrap()))
        } else {
          transformed_argument
        }
      }
      UnaryOperator::Void => match (need_val, transformed_argument) {
        (true, Some(argument)) => Some(self.ast.expression_unary(*span, *operator, argument)),
        (true, None) => Some(self.ast.void_0(*span)),
        (false, argument) => argument,
      },
      UnaryOperator::Delete => unreachable!(),
    }
  }

  fn transform_delete_expression(
    &self,
    node: &'a UnaryExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let need_delete = self.is_included(AstKind2::UnaryExpression(node));
    let effects = if let Some((member, chain_span)) = get_delete_member(&node.argument) {
      match self.transform_member_expression_read_in_chain(member, need_delete) {
        Ok(Some(argument)) if need_delete => {
          if matches!(member, MemberExpression::ComputedMemberExpression(_)) {
            self.record_dynamic_property_key();
          }
          let argument = if let Some(span) = chain_span {
            self.ast.expression_chain(span, argument.into_chain_element().unwrap())
          } else {
            argument
          };
          return Some(self.ast.expression_unary(node.span, node.operator, argument));
        }
        Ok(effects) | Err(effects) => effects,
      }
    } else if need_delete {
      let argument = self.clone_node(&node.argument);
      return Some(self.ast.expression_unary(node.span, node.operator, argument));
    } else {
      self.transform_expression(&node.argument, false)
    };

    if need_val {
      Some(build_effect!(
        self.ast,
        node.span,
        effects;
        self.ast.expression_boolean_literal(SPAN, true)
      ))
    } else {
      effects
    }
  }
}

fn get_delete_member<'a>(
  expression: &'a Expression<'a>,
) -> Option<(&'a MemberExpression<'a>, Option<Span>)> {
  let expression = expression.without_parentheses();
  match expression {
    match_member_expression!(Expression) => Some((expression.to_member_expression(), None)),
    Expression::ChainExpression(node) => match &node.expression {
      match_member_expression!(ChainElement) => {
        Some((node.expression.to_member_expression(), Some(node.span)))
      }
      _ => None,
    },
    _ => None,
  }
}

fn is_wrapped_identifier_reference<'a>(node: &'a Expression<'a>) -> bool {
  match node {
    Expression::Identifier(_) => true,
    Expression::ParenthesizedExpression(node) => is_wrapped_identifier_reference(&node.expression),
    _ => false,
  }
}
