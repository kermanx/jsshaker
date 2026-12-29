use oxc::ast::ast::{
  BigIntLiteral, BooleanLiteral, Expression, NullLiteral, NumericLiteral, RegExpLiteral,
  StringLiteral,
};

use crate::{Analyzer, entity::Entity, transformer::Transformer, utils::ast::AstKind2};

impl<'a> Analyzer<'a> {
  pub fn exec_string_literal(&mut self, node: &'a StringLiteral) -> Entity<'a> {
    if node.lone_surrogates {
      self.factory.unknown_string
    } else {
      self.exec_mangable_static_string(AstKind2::StringLiteral(node), &node.value)
    }
  }

  pub fn exec_numeric_literal(&mut self, node: &'a NumericLiteral) -> Entity<'a> {
    self.factory.number(node.value)
  }

  pub fn exc_big_int_literal(&mut self, node: &'a BigIntLiteral) -> Entity<'a> {
    self.factory.big_int(&node.value)
  }

  pub fn exec_boolean_literal(&mut self, node: &'a BooleanLiteral) -> Entity<'a> {
    self.factory.boolean(node.value)
  }

  pub fn exec_null_literal(&mut self, _node: &'a NullLiteral) -> Entity<'a> {
    self.factory.null
  }

  pub fn exec_regexp_literal(&mut self, _node: &'a RegExpLiteral<'a>) -> Entity<'a> {
    self.factory.unknown
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_string_literal(
    &self,
    node: &'a StringLiteral,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    let StringLiteral { span, value, .. } = node;
    need_val.then(|| {
      if node.lone_surrogates {
        Expression::StringLiteral(self.ast.alloc(self.clone_node(node)))
      } else {
        self.ast.expression_string_literal(
          *span,
          self.transform_mangable_static_string(AstKind2::StringLiteral(node), value),
          None,
        )
      }
    })
  }
}
