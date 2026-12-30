use oxc::{
  ast::ast::{Expression, MemberExpression},
  span::GetSpan,
};

use crate::{
  analyzer::Analyzer, ast::AstKind2, build_effect, dep::DepTrait, entity::Entity,
  transformer::Transformer, value::TypeofResult,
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
  fn property_key(self, analyzer: &mut Analyzer<'a>, dep: AstKind2<'a>) -> Entity<'a> {
    if matches!(dep, AstKind2::MemberExpression(_))
      && !self.node.optional()
      && self.object.value.has_nullish_alternative()
    {
      if self.object.test_nullish() == Some(true) {
        // The key is evaluated but never used for a lookup.
        analyzer.include((dep, self.object, self.key));
      } else {
        // Retain the failing path without exposing every field or pinning
        // the key spelling on the paths that reach the lookup.
        analyzer.include((
          dep,
          self.object.get_shallow_dep(analyzer.factory),
          self.key.get_shallow_dep(analyzer.factory),
        ));
      }
      analyzer.global_effect();
    }
    if matches!(self.node, MemberExpression::ComputedMemberExpression(_)) {
      if self.object.test_nullish() != Some(true)
        && self.key.test_nullish() != Some(true)
        && self.key.test_typeof().intersects(TypeofResult::Object | TypeofResult::Function)
      {
        // Keep the access when converting the key can call user code.
        analyzer.include((dep, self.object.get_shallow_dep(analyzer.factory), self.key));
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
    let dep = AstKind2::MemberExpression(self.node);
    let key = self.property_key(analyzer, dep);
    let value = if self.node.object().is_super()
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
    };
    // A throw or getter at another call can keep the read even when its
    // result folds here. Retain the lookup at each surviving callsite.
    if analyzer.config.advanced {
      analyzer.add_callsite_value_dep(dep, value);
    }
    value
  }

  pub fn write(self, analyzer: &mut Analyzer<'a>, value: Entity<'a>) {
    let dep = AstKind2::MemberExpression(self.node);
    let key = self.property_key(analyzer, dep);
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

  fn delete(self, analyzer: &mut Analyzer<'a>, dep: AstKind2<'a>) {
    let key = self.property_key(analyzer, dep);
    if !self.node.optional() && self.object.test_nullish() != Some(false) {
      // The computed key is evaluated before a nullish base throws.
      analyzer.include((
        dep,
        self.object.get_shallow_dep(analyzer.factory),
        self.key.get_shallow_dep(analyzer.factory),
      ));
      analyzer.global_effect();
    }
    self.object.delete_property(analyzer, dep, key);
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
    let (scope_count, object, undefined) = self.exec_member_expression_object_in_chain(node)?;
    // The key can still be conditional when this particular read is not.
    let guard = (scope_count > usize::from(node.optional()))
      .then(|| (AstKind2::MemberExpression(node), object.get_shallow_dep(self.factory)));
    let key = self.exec_member_key(node, guard);
    let value = MemberExpressionReference { node, object, key }.read(self);

    Ok((scope_count, value, undefined, object))
  }

  pub(super) fn exec_member_expression_delete(
    &mut self,
    node: &'a MemberExpression<'a>,
    dep: AstKind2<'a>,
  ) -> Entity<'a> {
    let Ok((scope_count, object, _)) = self.exec_member_expression_object_in_chain(node) else {
      return self.factory.r#true;
    };

    if matches!(node, MemberExpression::PrivateFieldExpression(_)) {
      self.add_diagnostic("SyntaxError: private fields can't be deleted");
      self.include_atom(dep);
    } else {
      // A key's effects must stay inside any preceding optional guard.
      let guard = (scope_count != 0).then(|| (dep, object.get_shallow_dep(self.factory)));
      let key = self.exec_member_key(node, guard);
      MemberExpressionReference { node, object, key }.delete(self, dep);
    }
    self.pop_multiple_cf_scopes(scope_count);

    if self.is_included(dep) {
      self.factory.computed(self.factory.unknown_boolean, dep)
    } else {
      self.factory.r#true
    }
  }

  fn exec_member_expression_object_in_chain(
    &mut self,
    node: &'a MemberExpression<'a>,
  ) -> Result<(usize, Entity<'a>, Option<Entity<'a>>), Entity<'a>> {
    let (mut scope_count, object, mut undefined) = self.exec_expression_in_chain(node.object())?;

    if node.optional() {
      undefined = self.enter_optional_chain(
        AstKind2::MemberExpression(node),
        object,
        scope_count,
        undefined,
      )?;
      scope_count += 1;
    }

    Ok((scope_count, object, undefined))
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
    dep: Option<impl DepTrait<'a> + 'a>,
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

      let object =
        self.transform_expression_in_chain(node.object(), need_optional && key_effect.is_some())?;
      return Ok(if need_optional && let Some(key_effect) = key_effect {
        Some(self.build_chain_expression_mock(node.span(), object.unwrap(), key_effect))
      } else {
        build_effect!(&self.ast, node.span(), object, key_effect)
      });
    }

    let object = self.transform_expression_in_chain(node.object(), true)?.unwrap();
    Ok(Some(match node {
      MemberExpression::ComputedMemberExpression(node) => {
        let key = self.transform_expression(&node.expression, true).unwrap();
        self.ast.member_expression_computed(node.span, object, key, need_optional).into()
      }
      MemberExpression::StaticMemberExpression(node) => {
        let property = self.transform_identifier_name(&node.property);
        self.ast.member_expression_static(node.span, object, property, need_optional).into()
      }
      MemberExpression::PrivateFieldExpression(node) => {
        let field = self.transform_private_identifier(&node.field, true).unwrap();
        self
          .ast
          .member_expression_private_field_expression(node.span, object, field, need_optional)
          .into()
      }
    }))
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
