use std::cell::RefCell;

use oxc::{
  allocator,
  ast::{
    NONE,
    ast::{
      Class, ClassElement, ClassType, MethodDefinitionKind, PropertyDefinitionType, PropertyKey,
      PropertyKind,
    },
  },
  span::GetSpan,
};

use crate::{
  analyzer::Analyzer,
  ast::{AstKind2, DeclarationKind},
  dep::DepAtom,
  entity::Entity,
  scope::variable_scope::DerivedConstructor,
  transformer::Transformer,
  utils::{CalleeNode, ClassData, PrivateMethod},
  value::{
    ArgumentsValue, ObjectPrototype, TypeofResult, cache::FnCacheTrackingData, call::FnCallInfo,
  },
};

impl<'a> Analyzer<'a> {
  pub fn exec_class(&mut self, node: &'a Class<'a>) -> Entity<'a> {
    let data_cell = self.allocator.alloc(RefCell::new(ClassData {
      initializing: true,
      included: false,
      constructor: None,
      keys: self.factory.vec(),
      private_methods: self.factory.vec(),
      super_class: None,
    }));

    let class_scope = self.push_variable_scope();
    if let Some(id) = &node.id {
      self.declare_binding_identifier(id, None, DeclarationKind::NamedFunctionInBody);
    }

    let (class, prototype) = self.new_function(CalleeNode::ClassConstructor(node, data_cell), true);
    let prototype = prototype.unwrap();
    let mut data = data_cell.borrow_mut();
    data.initializing = false;

    // 1. Execute super class
    data.super_class = node
      .super_class
      .as_ref()
      .map(|node| self.factory.computed(self.exec_expression(node), AstKind2::SuperExpr(node)));
    // Heritage expressions see the outer private environment. Each evaluation
    // of the class body introduces fresh names, even for the same AST node.
    let mut names = allocator::HashMap::new_in(self.allocator);
    for element in &node.body.body {
      if let Some(PropertyKey::PrivateIdentifier(key)) = element.property_key() {
        names.entry(key.name.as_str()).or_insert_with(|| {
          let name = self.factory.symbol(self.symbol_registry.alloc_private_name());
          self.factory.computed(name, AstKind2::PrivateIdentifier(key))
        });
      }
    }
    if !names.is_empty() {
      self.variable_scope_mut().private_names = Some(self.allocator.alloc(names));
    }

    if let Some(super_class) = &data.super_class {
      // Because we can't re-define the "prototype" property, this should be side-effect free
      if let Some((prototype_dep, super_statics, super_prototype)) =
        super_class.get_constructor_prototype(self, self.factory.no_dep)
      {
        class.statics.set_prototype(super_statics);
        prototype.set_prototype(super_prototype);
        prototype.add_extra_dep(prototype_dep);
      } else {
        let dep = self.factory.dep(*super_class);
        class.statics.set_prototype(ObjectPrototype::Unknown(dep));
        prototype.set_prototype(ObjectPrototype::Unknown(dep));
      }
    }

    // 2. Execute keys and find constructor
    for element in &node.body.body {
      let key = element.property_key().map(|node| {
        if !element.computed() {
          return self.exec_property_key(node, None);
        }
        // A retained key or field initializer effect still emits the key,
        // even when the method or the initialized value goes unused.
        let dep = AstKind2::PropertyKey(node);
        self.push_dependent_cf_scope(dep);
        let key = self.exec_property_key(node, None);
        self.pop_cf_scope();
        self.add_assoc_dep(dep, self.factory.always_mangable_dep(key));
        key
      });
      data.keys.push(key);
      if let ClassElement::PropertyDefinition(property) = element
        && let Some(value) = &property.value
      {
        self.link_inferred_name(value, key.unwrap());
      }

      if let ClassElement::MethodDefinition(method) = element
        && method.kind.is_constructor()
      {
        if data.constructor.is_some() {
          self.throw_builtin_error("A class may only have one constructor");
        }
        self.add_assoc_dep(
          AstKind2::ClassConstructor(node),
          self.dep(AstKind2::FormalParameters(&method.value.params)),
        );
        data.constructor = Some(method);
      }
    }
    drop(data);
    let data = data_cell.borrow();

    // Methods capture the class's super binding. Computed keys were evaluated
    // in the class name scope, where this and super resolve in the outer scope.
    let super_class = data.super_class.unwrap_or(self.factory.unknown);
    let instance_scope = self.push_variable_scope();
    self.variable_scope_mut().super_class = Some(super_class);
    self.pop_variable_scope();

    let static_scope = self.push_variable_scope();
    let scope = self.variable_scope_mut();
    scope.super_class = Some(super_class);
    scope.static_super = true;
    scope.this = Some(class.into());
    self.pop_variable_scope();

    // 3. Register methods
    let mut private_methods = self.factory.vec();
    for (index, (key, element)) in data.keys.iter().zip(node.body.body.iter()).enumerate() {
      if let ClassElement::MethodDefinition(node) = element {
        let kind = match node.kind {
          MethodDefinitionKind::Constructor => continue,
          MethodDefinitionKind::Method => PropertyKind::Init,
          MethodDefinitionKind::Get => PropertyKind::Get,
          MethodDefinitionKind::Set => PropertyKind::Set,
        };
        self.replace_variable_scope(Some(if node.r#static {
          static_scope
        } else {
          instance_scope
        }));
        // A comparison can observe the method without ever calling its body.
        let value = self.exec_function(&node.value);
        let value = self.factory.computed(value, AstKind2::PropertyKey(&node.key));
        self.add_assoc_dep(AstKind2::FormalParameters(&node.value.params), self.dep(key.unwrap()));
        self.replace_variable_scope(Some(class_scope));
        if node.r#static {
          class.statics.init_property(self, kind, key.unwrap(), value, true);
        } else if matches!(node.key, PropertyKey::PrivateIdentifier(_)) {
          private_methods.push(PrivateMethod { index, kind, value: value.into() });
        } else {
          prototype.init_property(self, kind, key.unwrap(), value, true);
        }
      }
    }
    drop(data);
    data_cell.borrow_mut().private_methods = private_methods;
    let data = data_cell.borrow();

    // 3.5. Execute member decorators (ES2025 Stage 3)
    for (index, element) in node.body.body.iter().enumerate() {
      match element {
        ClassElement::MethodDefinition(method) if !method.decorators.is_empty() => {
          // Skip constructor decorators (not allowed in ES2025 Stage 3)
          if method.kind.is_constructor() {
            continue;
          }

          let key = data.keys[index].unwrap();
          let is_static = method.r#static;
          if let Some(slot) = data.private_methods.iter().find(|entry| entry.index == index) {
            slot.value.set(self.exec_decorators(&method.decorators, slot.value.get()));
            continue;
          }
          let target = if is_static { class.statics } else { prototype };
          let this: crate::value::Value<'a> = if is_static { class } else { prototype };
          let original_value = target.get_property(self, this, self.factory.no_dep, key);
          let decorated_value = self.exec_decorators(&method.decorators, original_value);
          target.set_property(self, self.factory.no_dep, key, decorated_value);
        }
        ClassElement::PropertyDefinition(prop) if !prop.decorators.is_empty() => {
          // Field decorators receive undefined as the value
          let _decorated_initializer =
            self.exec_decorators(&prop.decorators, self.factory.undefined);

          // TODO: Store decorated initializer for later execution
          // For now, we just track that the decorator was executed
        }
        _ => {}
      }
    }

    // 4. Execute static blocks
    if let Some(id) = &node.id {
      self.init_binding_identifier(id, DeclarationKind::NamedFunctionInBody, Some(class.into()));
    }

    self.replace_variable_scope(Some(static_scope));
    for (index, element) in node.body.body.iter().enumerate() {
      match element {
        ClassElement::StaticBlock(node) => self.exec_static_block(node),
        ClassElement::MethodDefinition(_node) => {}
        ClassElement::PropertyDefinition(node) if node.r#static => {
          let key = data.keys[index].unwrap();
          let value = self.exec_property_definition(node);
          // The initializer or an earlier static block can expose the class
          // before this field exists. Its key and value are then observable.
          if class.statics.included_as_prototype.get() {
            self.include((class.statics, key, value));
            self.global_effect();
          } else {
            class.statics.init_property(self, PropertyKind::Init, key, value, true);
          }
        }
        _ => {}
      }
    }

    self.pop_variable_scope();
    self.pop_variable_scope();

    // 5. Execute class decorators (ES2025 Stage 3)
    let class = class.into();
    let class = if !node.decorators.is_empty() {
      self.exec_decorators(&node.decorators, class)
    } else {
      class
    };

    if data.included {
      self.include(class);
    }

    class
  }

  pub fn declare_class(&mut self, node: &'a Class<'a>, exporting: Option<DepAtom>) {
    self.declare_binding_identifier(node.id.as_ref().unwrap(), exporting, DeclarationKind::Class);
  }

  pub fn init_class(&mut self, node: &'a Class<'a>) -> Entity<'a> {
    let value = self.exec_class(node);

    self.init_binding_identifier(node.id.as_ref().unwrap(), DeclarationKind::Class, Some(value));

    value
  }

  pub fn call_class_constructor(
    &mut self,
    node: &'a Class<'a>,
    data_cell: &'a RefCell<ClassData<'a>>,
    info: &FnCallInfo<'a>,
  ) -> (Entity<'a>, FnCacheTrackingData<'a>) {
    let Ok(data) = data_cell.try_borrow() else {
      return (self.factory.undefined, FnCacheTrackingData::worst_case());
    };
    if info.include && data.initializing {
      drop(data);
      let mut data = data_cell.borrow_mut();
      data.included = true;
      return (self.factory.undefined, FnCacheTrackingData::worst_case());
    }

    let factory = self.factory;

    self.push_call_scope(info, false, false);
    let super_class = data.super_class.unwrap_or(self.factory.undefined);
    if data.super_class.is_some() {
      let derived = self.allocator.alloc(DerivedConstructor {
        scope: self.call_scope().body_variable_scope,
        cf_depth: self.call_scope().cf_scope_depth,
        target: info.this,
        node,
        data: data_cell,
      });
      self.variable_scope_mut().derived = Some(derived);
    } else {
      self.variable_scope_mut().this = Some(info.this);
    }
    let variable_scope = self.variable_scope_mut();
    variable_scope.arguments =
      Some((info.args, factory.vec(/* later filled by formal parameters */)));
    variable_scope.super_class = Some(super_class);

    if let Some(id) = &node.id {
      self.declare_binding_identifier(id, None, DeclarationKind::NamedFunctionInBody);
      self.init_binding_identifier(
        id,
        DeclarationKind::NamedFunctionInBody,
        Some(info.func.into()),
      );
    }

    if data.super_class.is_none() {
      self.init_instance_fields(node, &data, info.this);
    }

    if let Some(constructor) = data.constructor {
      let function = constructor.value.as_ref();
      let dep = self.factory.dep(AstKind2::Function(function));
      self.cf_scope_mut().push_dep(dep);
      self.exec_formal_parameters(&function.params, info.args, DeclarationKind::FunctionParameter);
      self.exec_function_body(function.scope_id(), function.body.as_ref().unwrap());
      if info.include {
        self.include_return_values();
      }
      let this = self.variable_scope().this;
      let (mut ret_val, _) = self.pop_call_scope();
      if data.super_class.is_some() {
        // Derived completion observes the return type and whether super() ran,
        // even when no one uses the constructed value. A callback's caller
        // can catch the exception outside the analyzed code.
        self.add_assoc_dep(
          AstKind2::ClassConstructor(node),
          factory.dep((
            dep,
            super_class.get_shallow_dep(factory),
            ret_val.get_shallow_dep(factory),
          )),
        );
        let returns_object = (TypeofResult::Object | TypeofResult::Function)
          .contains(ret_val.test_typeof())
          && ret_val.test_nullish() == Some(false);
        let returns_this = this.is_some() && ret_val.test_is_undefined() == Some(true);
        if !returns_object && !returns_this {
          self.include(info.call_dep);
          self.global_effect();
        }
        if let Some(this) = this {
          ret_val = self.constructor_result(ret_val, this);
        }
      }
      let ret_val = self.factory.computed(ret_val, dep);
      (ret_val, FnCacheTrackingData::worst_case())
    } else if data.super_class.is_some() {
      // An implicit super call forwards values, but the original argument
      // syntax can belong to a different module and symbol table.
      let args = ArgumentsValue { source: None, ..info.args };
      let ret_val = self.call_super_constructor(AstKind2::ClassConstructor(node), args);
      self.pop_call_scope();
      (ret_val, FnCacheTrackingData::worst_case())
    } else {
      let (_, cache_tracking) = self.pop_call_scope();
      (self.factory.undefined, cache_tracking)
    }
  }

  pub fn call_super_constructor(
    &mut self,
    dep: AstKind2<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    // Arrow functions inherit the enclosing constructor's super binding.
    let Some(derived) = self.scoping.variable.iter_rev().find_map(|scope| scope.derived) else {
      return self.factory.unknown;
    };
    let scope = derived.scope;
    let data = derived.data.borrow();
    let base = data.super_class.unwrap();
    self.retain_invalid_call(dep, base, &args);
    let result = base.call(self, dep, derived.target, args);
    if result.test_typeof().is_empty() {
      return result;
    }
    let this = self.constructor_result(result, derived.target);
    let binding = &mut self.scoping.variable.get_mut(scope).this;
    let repeated = binding.is_some();
    // Different branches can call super() with different receivers.
    *binding = Some(self.factory.optional_union(this, *binding));

    // A retained constructor needs the path to super(), even if the base is
    // pure. Dropping extends would move field effects before the body.
    if let Some(constructor) = data.constructor {
      let (path, conditional) = self.get_exec_dep(derived.cf_depth + 1);
      // An optional super() can leave this uninitialized. Calling it twice
      // throws even if both base constructor calls are otherwise pure.
      if conditional || repeated || self.scoping.cf.data_at(derived.cf_depth).non_det() {
        self.global_effect();
      }
      self.add_assoc_dep(AstKind2::Function(&constructor.value), self.factory.dep((path, dep)));
    }
    let previous = self.replace_variable_scope(Some(scope));
    self.push_variable_scope();
    self.variable_scope_mut().this = Some(this);
    self.init_instance_fields(derived.node, &data, this);
    self.pop_variable_scope();
    self.replace_variable_scope(previous);
    this
  }

  fn init_instance_fields(&mut self, node: &'a Class<'a>, data: &ClassData<'a>, this: Entity<'a>) {
    // Private methods and accessors are installed on each instance before any
    // field initializer runs, including on a receiver returned by super().
    for method in &data.private_methods {
      self.init_instance_property(
        this,
        data.keys[method.index].unwrap(),
        method.value.get(),
        method.kind,
      );
    }
    for (key, element) in data.keys.iter().zip(node.body.body.iter()) {
      if let ClassElement::PropertyDefinition(node) = element
        && !node.r#static
      {
        let value = self.exec_property_definition(node);
        self.init_instance_property(this, key.unwrap(), value, PropertyKind::Init);
      }
    }
  }

  fn init_instance_property(
    &mut self,
    this: Entity<'a>,
    key: Entity<'a>,
    value: Entity<'a>,
    kind: PropertyKind,
  ) {
    let key = self.factory.computed(key, value.get_shallow_dep(self.factory));
    // DefineField bypasses inherited accessors. A base constructor can also
    // return a receiver that has already escaped.
    if let Some(object) = this.value.as_object()
      && object.try_init_instance_property(
        self,
        this.get_shallow_dep(self.factory),
        key,
        value,
        kind,
      )
    {
      return;
    }
    self.include((this, key, value));
    self.global_effect();
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_class(
    &self,
    node: &'a Class<'a>,
    need_val: bool,
  ) -> Option<allocator::Box<'a, Class<'a>>> {
    let Class { r#type, span, id, super_class, body, .. } = node;
    let transformed_id = id.as_ref().and_then(|node| self.transform_binding_identifier(node));
    let mut transformed_body = self.ast.vec();

    let super_class = super_class.as_ref().and_then(|node| {
      if self.is_included(AstKind2::SuperExpr(node)) {
        self.transform_expression(node, true)
      } else {
        if let Some(effect) = self.transform_expression(node, false) {
          // The extends expression uses the same outer context as computed keys.
          let span = effect.span();
          let mut expressions = self.ast.vec1(effect);
          expressions.push(self.build_unused_expression(span));
          let key = self.ast.expression_sequence(span, expressions);
          transformed_body.push(self.build_class_key_effect(PropertyKey::from(key)));
        }
        None
      }
    });

    for element in &body.body {
      if let Some(element) = match element {
        ClassElement::StaticBlock(node) => {
          self.has_super_class.borrow_mut().push(false);
          let block = self.transform_static_block(node).map(ClassElement::StaticBlock);
          self.has_super_class.borrow_mut().pop();
          block
        }
        ClassElement::MethodDefinition(node) => {
          self.transform_method_definition(node, super_class.is_some())
        }
        ClassElement::PropertyDefinition(node) => self.transform_property_definition(node),
        node => Some(self.clone_node(node)),
      } {
        transformed_body.push(element);
      }
    }

    let decorators = self.transform_decorators(&node.decorators);
    if !need_val
      && transformed_id.is_none()
      && super_class.is_none()
      && transformed_body.is_empty()
      && decorators.is_empty()
    {
      return None;
    }

    let id = if self.config.preserve_function_name
      || self.is_included(AstKind2::ClassConstructor(node))
    {
      self.clone_node(id)
    } else if *r#type == ClassType::ClassDeclaration {
      transformed_id.or_else(|| id.as_ref().map(|id| self.build_unused_binding_identifier(id.span)))
    } else {
      transformed_id
    };

    Some(self.ast.alloc_class(
      *span,
      *r#type,
      decorators,
      id,
      NONE,
      super_class,
      NONE,
      self.ast.vec(),
      self.ast.class_body(body.span, transformed_body),
      false,
      false,
    ))
  }

  fn build_class_key_effect(&self, key: PropertyKey<'a>) -> ClassElement<'a> {
    self.ast.class_element_property_definition(
      key.span(),
      PropertyDefinitionType::PropertyDefinition,
      self.ast.vec(),
      key,
      NONE,
      None,
      true,
      false,
      false,
      false,
      false,
      false,
      false,
      None,
    )
  }
}
