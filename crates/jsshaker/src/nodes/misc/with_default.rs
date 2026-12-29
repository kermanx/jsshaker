use oxc::ast::ast::Expression;
use oxc_syntax::operator::LogicalOperator;

use crate::{analyzer::Analyzer, entity::Entity, transformer::Transformer, utils::ast::AstKind2};

impl<'a> Analyzer<'a> {
  pub fn exec_with_default(
    &mut self,
    default: &'a Expression<'a>,
    original: Entity<'a>,
  ) -> Entity<'a> {
    let original_prim = original.coerce_primitive(self);
    let original_dep = original.get_shallow_dep(self.factory);
    let (maybe_original, maybe_fallback) = match original_prim.test_is_undefined() {
      Some(true) => (false, true),
      Some(false) => (true, false),
      None => (true, true),
    };

    let forward_original = |analyzer: &mut Analyzer<'a>| {
      analyzer.forward_logical_left_val(
        AstKind2::WithDefault(default),
        original,
        original_prim,
        maybe_original,
        maybe_fallback,
      )
    };
    let exec_fallback = |analyzer: &mut Analyzer<'a>| {
      let conditional_dep = analyzer.push_logical_right_cf_scope(
        AstKind2::WithDefault(default),
        original_prim,
        maybe_original,
        maybe_fallback,
      );

      // The original value still controls evaluation of an emitted default.
      analyzer.cf_scope_mut().push_dep(original_dep);
      let val = analyzer.factory.computed(analyzer.exec_expression(default), conditional_dep);

      analyzer.pop_cf_scope();

      val
    };

    let result = match (maybe_original, maybe_fallback) {
      (true, false) => forward_original(self),
      (false, true) => exec_fallback(self),
      (true, true) => {
        let original = forward_original(self);
        let fallback = exec_fallback(self);
        self.factory.logical_result(original, fallback, LogicalOperator::Coalesce)
      }
      (false, false) => unreachable!(),
    };

    self.factory.computed(result, original_dep)
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_with_default(
    &self,
    default: &'a Expression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let (_, _, maybe_fallback) = self.get_conditional_result(AstKind2::WithDefault(default), false);
    if maybe_fallback { self.transform_initializer(default, need_val) } else { None }
  }
}
