use oxc::{
  ast::{
    NONE,
    ast::{CallExpression, Expression},
  },
  span::SPAN,
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, build_effect, entity::Entity, transformer::Transformer,
};

impl<'a> Analyzer<'a> {
  pub fn exec_call_expression(&mut self, node: &'a CallExpression) -> Entity<'a> {
    let (scope_count, value, undefined) = self.exec_call_expression_in_chain(node).unwrap();

    assert_eq!(scope_count, 0);
    assert!(undefined.is_none());

    value
  }

  /// Returns (short-circuit, value)
  pub fn exec_call_expression_in_chain(
    &mut self,
    node: &'a CallExpression,
  ) -> Result<(usize, Entity<'a>, Option<Entity<'a>>), Entity<'a>> {
    if node.callee.is_super() {
      let args = self.exec_arguments(&node.arguments);
      let callsite = AstKind2::CallExpression(node);
      let previous = std::mem::replace(&mut self.scoping.current_callsite, callsite);
      let this = self.call_super_constructor(callsite, args);
      self.scoping.current_callsite = previous;
      return Ok((0, this, None));
    }

    let callsite = AstKind2::CallExpression(node);
    let (scope_count, callee, undefined, this) = self.exec_call_target(node)?;
    // An argument effect cannot be lifted out of an earlier optional
    // operation, even if the call at the end of the chain is pure.
    let args = if scope_count > usize::from(node.optional) && !node.arguments.is_empty() {
      self.push_dependent_cf_scope((callsite, callee.get_shallow_dep(self.factory)));
      let args = self.exec_arguments(&node.arguments);
      self.pop_cf_scope();
      args
    } else {
      self.exec_arguments(&node.arguments)
    };

    self.retain_invalid_call(callsite, callee, &args);
    // An inner invocation can return to a different candidate of the same call.
    let previous = std::mem::replace(&mut self.scoping.current_callsite, callsite);
    let ret_val = callee.call(self, callsite, this, args);
    self.scoping.current_callsite = previous;

    Ok((scope_count, ret_val, undefined))
  }

  // Check the whole callee before dispatch. A nullish alternative of
  // an optional call can be skipped, but a non-callable target still throws.
  pub(super) fn retain_invalid_call(
    &mut self,
    callsite: AstKind2<'a>,
    callee: Entity<'a>,
    args: &crate::value::ArgumentsValue<'a>,
  ) {
    let ty = callee.test_typeof();
    if !ty.is_empty() && !ty.intersects(crate::value::TypeofResult::Function) {
      self.include((callsite, callee, *args));
      self.global_effect();
    }
  }

  // Finish resolving optional chains before descending into the callee.
  fn exec_call_target(
    &mut self,
    node: &'a CallExpression,
  ) -> Result<(usize, Entity<'a>, Option<Entity<'a>>, Entity<'a>), Entity<'a>> {
    let (mut scope_count, callee, mut undefined, this) = self.exec_callee(&node.callee)?;

    if node.optional {
      undefined = self.enter_optional_chain(
        AstKind2::CallExpression(node),
        callee,
        scope_count,
        undefined,
      )?;
      scope_count += 1;
    }

    Ok((scope_count, callee, undefined, this))
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_call_expression(
    &self,
    node: &'a CallExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    self.transform_call_expression_in_chain(node, need_val).unwrap()
  }

  pub fn transform_call_expression_in_chain(
    &self,
    node: &'a CallExpression<'a>,
    need_val: bool,
  ) -> Result<Option<Expression<'a>>, Option<Expression<'a>>> {
    let dep_id = AstKind2::CallExpression(node);

    let CallExpression { span, callee, arguments, optional, .. } = node;

    let (need_optional, must_short_circuit) = self.get_chain_result(dep_id, *optional, need_val);

    if must_short_circuit {
      let callee = self.transform_expression_in_chain(callee, false)?;
      return Err(callee);
    }

    let need_call = need_val
      || self.is_included(dep_id)
      || (callee.is_super() && self.has_super_class.borrow().last().copied().unwrap_or(false));

    if !need_call {
      let args_effect = self.transform_arguments_no_call(arguments);
      let Some(args_effect) = build_effect!(&self.ast, SPAN, args_effect) else {
        return self.transform_expression_in_chain(callee, false);
      };
      let callee = self.transform_expression_in_chain(callee, need_optional)?;
      return Ok(if need_optional {
        Some(self.build_chain_expression_mock(*span, callee.unwrap(), args_effect))
      } else {
        build_effect!(&self.ast, *span, callee, args_effect)
      });
    }

    let callee = self.transform_callee(callee, true)?.unwrap();
    let arguments = self.transform_arguments_need_call(arguments);

    Ok(Some(self.ast.expression_call(*span, callee, NONE, arguments, need_optional)))
  }
}
