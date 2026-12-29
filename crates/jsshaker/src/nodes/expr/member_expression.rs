use oxc::{
  ast::ast::{
    ComputedMemberExpression, Expression, MemberExpression, PrivateFieldExpression,
    StaticMemberExpression,
  },
  span::GetSpan,
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, build_effect, entity::Entity, transformer::Transformer,
  value::TypeofResult,
};

pub type MemberExpressionReadResult<'a> =
  Result<(usize, Entity<'a>, Option<Entity<'a>>, Entity<'a>), Entity<'a>>;

#[derive(Clone, Copy)]
pub struct MemberExpressionReference<'a> {
  node: &'a MemberExpression<'a>,
  object: Entity<'a>,
  key: Entity<'a>,
}

impl<'a> MemberExpressionReference<'a> {
  fn property_key(self, analyzer: &mut Analyzer<'a>) -> Entity<'a> {
    if matches!(self.node, MemberExpression::ComputedMemberExpression(_)) {
      if self.object.test_nullish() != Some(true)
        && self.key.test_nullish() != Some(true)
        && self.key.test_typeof().intersects(TypeofResult::Object | TypeofResult::Function)
      {
        // Keep the access when converting the key can call user code.
        analyzer.include((
          AstKind2::MemberExpression(self.node),
          self.object.get_shallow_dep(analyzer.factory),
          self.key,
        ));
        analyzer.global_effect();
      }
      let key = self.key.coerce_property_key(analyzer);
      analyzer.add_key_dep(key);
      key
    } else {
      self.key
    }
  }

  pub fn read(self, analyzer: &mut Analyzer<'a>) -> Entity<'a> {
    let key = self.property_key(analyzer);
    let dep = AstKind2::MemberExpression(self.node);
    if self.node.object().is_super()
      && let Some(base) = self.object.as_object()
    {
      let this = analyzer.get_this();
      let dep = analyzer.dep((
        dep,
        self.object.get_shallow_dep(analyzer.factory),
        this.get_shallow_dep(analyzer.factory),
      ));
      base.get_property(analyzer, this.value, dep, key)
    } else {
      self.object.get_property(analyzer, dep, key)
    }
  }

  pub fn write(self, analyzer: &mut Analyzer<'a>, value: Entity<'a>) {
    let key = self.property_key(analyzer);
    let dep = AstKind2::MemberExpression(self.node);
    let object = self.object;

    analyzer.add_assoc_dep(dep, object.get_shallow_dep(analyzer.factory));

    if self.node.object().is_super() {
      analyzer.push_non_det_cf_scope();
      object.set_property(analyzer, dep, key, value);
      analyzer.get_this().set_property(analyzer, dep, key, value);
      analyzer.pop_cf_scope();
    } else {
      object.set_property(analyzer, dep, key, value);
    }
  }
}

impl<'a> Analyzer<'a> {
  pub fn exec_member_expression_read(&mut self, node: &'a MemberExpression<'a>) -> Entity<'a> {
    let (scope_count, value, undefined, _) =
      self.exec_member_expression_read_in_chain(node).unwrap();

    assert_eq!(scope_count, 0);
    assert!(undefined.is_none());

    value
  }

  /// Returns (scope_count, value, forwarded_undefined, object)
  pub fn exec_member_expression_read_in_chain(
    &mut self,
    node: &'a MemberExpression<'a>,
  ) -> MemberExpressionReadResult<'a> {
    let (mut scope_count, object, mut undefined) = self.exec_expression_in_chain(node.object())?;

    let dep_id = AstKind2::MemberExpression(node);

    if node.optional() {
      let object_prim = object.coerce_primitive(self);

      let maybe_left = match object_prim.test_nullish() {
        Some(true) => {
          self.pop_multiple_cf_scopes(scope_count);
          return Err(self.forward_logical_left_val(
            dep_id,
            self.factory.undefined,
            self.factory.undefined,
            true,
            false,
          ));
        }
        Some(false) => false,
        None => {
          undefined = Some(self.forward_logical_left_val(
            dep_id,
            undefined.unwrap_or(self.factory.undefined),
            undefined.unwrap_or(self.factory.undefined),
            true,
            false,
          ));
          true
        }
      };

      self.push_logical_right_cf_scope(dep_id, object_prim, maybe_left, true);
      scope_count += 1;
    }

    let key = self.exec_member_key(node, None);
    let value = MemberExpressionReference { node, object, key }.read(self);

    Ok((scope_count, value, undefined, object))
  }

  pub fn exec_member_expression_reference(
    &mut self,
    node: &'a MemberExpression<'a>,
  ) -> MemberExpressionReference<'a> {
    let object = self.exec_expression(node.object());
    let key = self.exec_member_key(node, Some(object));
    MemberExpressionReference { node, object, key }
  }

  fn exec_member_key(
    &mut self,
    node: &'a MemberExpression<'a>,
    dep: Option<Entity<'a>>,
  ) -> Entity<'a> {
    match node {
      MemberExpression::ComputedMemberExpression(node) => {
        self.exec_expression_with_dependency(&node.expression, dep)
      }
      MemberExpression::StaticMemberExpression(node) => self.exec_identifier_name(&node.property),
      MemberExpression::PrivateFieldExpression(node) => self.exec_private_identifier(&node.field),
    }
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_member_expression_read(
    &self,
    node: &'a MemberExpression<'a>,
    need_val: bool,
  ) -> Option<Expression<'a>> {
    self.transform_member_expression_read_in_chain(node, need_val).unwrap()
  }

  pub fn transform_member_expression_read_in_chain(
    &self,
    node: &'a MemberExpression<'a>,
    need_val: bool,
  ) -> Result<Option<Expression<'a>>, Option<Expression<'a>>> {
    let dep_id = AstKind2::MemberExpression(node);

    let (need_optional, must_short_circuit) =
      self.get_chain_result(dep_id, node.optional(), need_val);

    if must_short_circuit {
      let object = self.transform_expression_in_chain(node.object(), false)?;
      return Err(object);
    }

    let need_read = need_val || self.is_included(dep_id);

    if !need_read {
      let key_effect = match node {
        MemberExpression::ComputedMemberExpression(node) => {
          self.transform_expression(&node.expression, false)
        }
        _ => None,
      };

      let Some(key_effect) = key_effect else {
        return self.transform_expression_in_chain(node.object(), false);
      };
      let object = self.transform_expression_in_chain(node.object(), need_optional)?;
      return Ok(if need_optional {
        Some(self.build_chain_expression_mock(node.span(), object.unwrap(), key_effect))
      } else {
        build_effect!(&self.ast, node.span(), object, key_effect)
      });
    }

    Ok(match node {
      MemberExpression::ComputedMemberExpression(node) => {
        let ComputedMemberExpression { span, object, expression, .. } = node.as_ref();

        let object = self.transform_expression_in_chain(object, need_read)?.unwrap();
        let key = self.transform_expression(expression, need_read);

        if need_read {
          Some(Expression::from(self.ast.member_expression_computed(
            *span,
            object,
            key.unwrap(),
            need_optional,
          )))
        } else {
          build_effect!(&self.ast, *span, object, key)
        }
      }
      MemberExpression::StaticMemberExpression(node) => {
        let StaticMemberExpression { span, object, property, .. } = node.as_ref();

        let object = self.transform_expression(object, need_read);

        if need_read {
          Some(Expression::from(self.ast.member_expression_static(
            *span,
            object.unwrap(),
            self.transform_identifier_name(property),
            need_optional,
          )))
        } else {
          object
        }
      }
      MemberExpression::PrivateFieldExpression(node) => {
        let PrivateFieldExpression { span, object, field, .. } = node.as_ref();

        let object = self.transform_expression(object, need_read);

        if need_read {
          Some(
            self
              .ast
              .member_expression_private_field_expression(
                *span,
                object.unwrap(),
                self.transform_private_identifier(field, true).unwrap(),
                need_optional,
              )
              .into(),
          )
        } else {
          object
        }
      }
    })
  }

  pub fn transform_member_reference_effect(
    &self,
    node: &'a MemberExpression<'a>,
  ) -> Option<Expression<'a>> {
    let object = self.transform_expression(node.object(), false);
    let key = match node {
      MemberExpression::ComputedMemberExpression(node) => {
        self.transform_expression(&node.expression, false)
      }
      _ => None,
    };
    build_effect!(self.ast, node.span(), object, key)
  }

  pub fn transform_member_expression_write(
    &self,
    node: &'a MemberExpression<'a>,
    keep_reference_effects: bool,
  ) -> Option<MemberExpression<'a>> {
    let need_write = self.is_included(AstKind2::MemberExpression(node));
    if !need_write
      && (!keep_reference_effects || self.transform_member_reference_effect(node).is_none())
    {
      return None;
    }

    let object = self.transform_expression(node.object(), true).unwrap();
    Some(match node {
      MemberExpression::ComputedMemberExpression(node) => {
        self.record_dynamic_property_key();
        let key = self.transform_expression(&node.expression, true).unwrap();
        self.ast.member_expression_computed(node.span, object, key, false)
      }
      MemberExpression::StaticMemberExpression(node) => {
        let property = self.transform_identifier_name(&node.property);
        self.ast.member_expression_static(node.span, object, property, false)
      }
      MemberExpression::PrivateFieldExpression(node) => {
        let field = self.transform_private_identifier(&node.field, true).unwrap();
        self.ast.member_expression_private_field_expression(node.span, object, field, false)
      }
    })
  }
}
