use oxc::{
  allocator,
  ast::{
    AstKind, NONE,
    ast::{Expression, Function, FunctionType, PropertyKind},
  },
};

use crate::{
  analyzer::Analyzer,
  ast::{AstKind2, DeclarationKind},
  dep::{CustomDepTrait, DepAtom},
  entity::Entity,
  transformer::Transformer,
  utils::CalleeNode,
  value::{TypeofResult, cache::FnCacheTrackingData, call::FnCallInfo},
};

impl<'a> Analyzer<'a> {
  // A property or assignment target can supply an observable function name.
  pub fn link_inferred_name(
    &mut self,
    expr: &'a Expression<'a>,
    key: impl CustomDepTrait<'a> + 'a,
  ) {
    let signature = match expr.without_parentheses() {
      Expression::FunctionExpression(f) if f.id.is_none() => AstKind2::FormalParameters(&f.params),
      Expression::ArrowFunctionExpression(f) => AstKind2::FormalParameters(&f.params),
      Expression::ClassExpression(c) if c.id.is_none() => AstKind2::ClassConstructor(c),
      _ => return,
    };
    self.add_assoc_dep(signature, self.dep(key));
  }

  pub fn exec_function(&mut self, node: &'a Function<'a>) -> Entity<'a> {
    if self.has_no_shake_notation(node.span) {
      return self.factory.computed_unknown(AstKind2::FunctionNoShake(node));
    }
    let node_id = self.semantic().scoping().get_node_id(node.scope_id());
    let method = match self.semantic().nodes().parent_kind(node_id) {
      AstKind::MethodDefinition(_) => true,
      AstKind::ObjectProperty(property) => property.method || property.kind != PropertyKind::Init,
      _ => false,
    };
    let has_prototype = node.generator || (!node.r#async && !method);
    self.new_function(CalleeNode::Function(node), has_prototype).0.into()
  }

  pub fn declare_function(
    &mut self,
    node: &'a Function<'a>,
    exporting: Option<DepAtom>,
  ) -> Entity<'a> {
    let entity = self.exec_function(node);

    if let Some(id) = node.id.as_ref() {
      self.declare_symbol(
        id.symbol_id(),
        AstKind2::BindingIdentifier(id),
        exporting,
        DeclarationKind::Function,
        Some(self.factory.computed(entity, AstKind2::BindingIdentifier(id))),
      );
    }

    entity
  }

  fn bind_this(&self, node: &Function<'a>, this: Entity<'a>) -> Entity<'a> {
    let factory = self.factory;
    // OrdinaryCallBindThis uses the callee's strictness. Non-strict
    // functions substitute the global object or box primitive receivers.
    if self.config.script
      && !self.semantic().scoping().scope_flags(node.scope_id()).is_strict_mode()
    {
      match this.test_nullish() {
        Some(true) => factory.computed(self.builtins.globals["globalThis"], this),
        Some(false) if !this.test_typeof().intersects(TypeofResult::_Primitive) => this,
        // An escaped callback may also be called without a receiver.
        None if !self.config.external_global_writes => {
          factory.union((factory.computed_unknown(this), self.builtins.globals["globalThis"]))
        }
        _ => factory.computed_unknown(this),
      }
    } else {
      this
    }
  }

  pub fn call_function(
    &mut self,
    node: &'a Function<'a>,
    info: &FnCallInfo<'a>,
  ) -> (Entity<'a>, FnCacheTrackingData<'a>) {
    let runner = move |analyzer: &mut Analyzer<'a>, info: &FnCallInfo<'a>| {
      analyzer.push_call_scope(info, node.r#async, node.generator);

      let factory = analyzer.factory;
      let this = analyzer.bind_this(node, info.this);
      let variable_scope = analyzer.variable_scope_mut();
      variable_scope.this = Some(this);
      variable_scope.super_class = info.include.then_some(factory.unknown);
      variable_scope.arguments =
        Some((info.args, factory.vec(/* later filled by formal parameters */)));

      let declare_in_body = node.r#type == FunctionType::FunctionExpression && node.id.is_some();
      if declare_in_body {
        let id = node.id.as_ref().unwrap();
        analyzer.declare_symbol(
          id.symbol_id(),
          AstKind2::BindingIdentifier(id),
          None,
          DeclarationKind::NamedFunctionInBody,
          Some(analyzer.factory.computed(info.func.into(), AstKind2::BindingIdentifier(id))),
        );
      }

      analyzer.exec_formal_parameters(&node.params, info.args, DeclarationKind::FunctionParameter);
      analyzer.exec_function_body(node.scope_id(), node.body.as_ref().unwrap());

      if info.include {
        analyzer.include_return_values();
      }

      analyzer.pop_call_scope()
    };

    if !info.include && (node.r#async || node.generator) {
      // Too complex to analyze the control flow, thus run exhaustively
      let info = *info;
      self.exec_async_or_generator_fn(move |analyzer| {
        runner(analyzer, &info).0.include(analyzer);
        analyzer.factory.never
      });
      (self.factory.unknown, FnCacheTrackingData::worst_case())
    } else {
      runner(self, info)
    }
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_function(
    &self,
    node: &'a Function<'a>,
    need_val: bool,
  ) -> Option<allocator::Box<'a, Function<'a>>> {
    if self.config.advanced && self.is_included(AstKind2::FunctionNoShake(node)) {
      return Some(self.ast.alloc(self.clone_node(node)));
    }

    let Function { r#type, span, id, generator, r#async, params, body, .. } = node;

    let need_id = id.as_ref().is_some_and(|id| self.is_included(AstKind2::BindingIdentifier(id)));
    let keep_id = need_id
      || self.config.preserve_function_name
      || self.is_included(AstKind2::FormalParameters(params));
    if self.is_included(AstKind2::Function(node)) {
      let old_declaration_only = self.declaration_only.replace(false);

      let params = self.transform_formal_parameters(params);

      let body =
        body.as_ref().map(|body| self.transform_function_body(node.scope_id.get().unwrap(), body));

      if let Some(id) = id {
        let symbol = id.symbol_id.get().unwrap();
        self.update_var_decl_state(symbol, true);
      }

      self.declaration_only.set(old_declaration_only);

      Some(self.ast.alloc_function(
        *span,
        *r#type,
        if keep_id { id.clone() } else { None },
        *generator,
        *r#async,
        false,
        NONE,
        NONE,
        params,
        NONE,
        body,
      ))
    } else if need_val || need_id {
      Some(self.ast.alloc_function(
        *span,
        *r#type,
        if keep_id { id.clone() } else { None },
        *generator,
        *r#async,
        false,
        NONE,
        NONE,
        self.transform_uncalled_formal_parameters(params),
        NONE,
        Some(self.ast.function_body(params.span, self.ast.vec(), self.ast.vec())),
      ))
    } else {
      None
    }
  }
}
