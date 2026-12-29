use oxc::{
  allocator,
  ast::ast::{IdentifierReference, PropertyKey},
};

use crate::{analyzer::Analyzer, ast::AstKind2, entity::Entity, transformer::Transformer};

impl<'a> Analyzer<'a> {
  pub fn exec_identifier_reference_read(
    &mut self,
    node: &'a IdentifierReference<'a>,
  ) -> Entity<'a> {
    let reference = self.semantic().scoping().get_reference(node.reference_id());
    let symbol = reference.symbol_id();

    let dep = AstKind2::IdentifierReference(node);

    if let Some(symbol) = symbol {
      // Known symbol
      if let Some(value) = self.read_symbol(symbol) {
        value
      } else {
        // TDZ
        self.include(dep);
        self.factory.unknown
      }
    } else if node.name == "arguments" {
      // The `arguments` object
      let arguments_included = self.include_arguments();
      self.call_scope_mut().need_include_arguments = !arguments_included;
      self.factory.unknown
    } else if let Some(global) = self.builtins.globals.get(node.name.as_str()) {
      if matches!(node.name.as_str(), "undefined" | "Infinity" | "NaN") {
        return *global;
      }
      let object = self.builtins.globals["globalThis"];
      object.get_property(self, dep, self.factory.unmangable_string(&node.name))
    } else {
      // Unknown global
      if self.config.unknown_global_side_effects {
        self.include(dep);
        self.global_effect();
      }
      self.factory.unknown
    }
  }

  pub fn exec_identifier_reference_write(
    &mut self,
    node: &'a IdentifierReference<'a>,
    value: Entity<'a>,
  ) {
    let dep = AstKind2::IdentifierReference(node);
    let value = self.factory.computed(value, dep);

    let reference = self.semantic().scoping().get_reference(node.reference_id());
    assert!(reference.is_write());
    let symbol = reference.symbol_id();

    if let Some(symbol) = symbol {
      self.write_symbol(symbol, value);
    } else if self.builtins.globals.contains_key(node.name.as_str()) {
      let object = self.builtins.globals["globalThis"];
      object.set_property(self, dep, self.factory.unmangable_string(&node.name), value);
    } else {
      self.include(dep);
      self.include(value);
      self.global_effect();
    }
  }

  pub fn exec_identifier_reference_as_key(
    &mut self,
    node: &'a IdentifierReference<'a>,
  ) -> Entity<'a> {
    self.exec_mangable_static_string(AstKind2::IdentifierReference(node), &node.name)
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_identifier_reference_read(
    &self,
    node: &'a IdentifierReference<'a>,
    need_val: bool,
  ) -> Option<allocator::Box<'a, IdentifierReference<'a>>> {
    self.transform_identifier_reference(node, need_val)
  }

  pub fn transform_identifier_reference_write(
    &self,
    node: &'a IdentifierReference<'a>,
  ) -> Option<allocator::Box<'a, IdentifierReference<'a>>> {
    self.transform_identifier_reference(node, false)
  }

  fn transform_identifier_reference(
    &self,
    node: &'a IdentifierReference<'a>,
    need_val: bool,
  ) -> Option<allocator::Box<'a, IdentifierReference<'a>>> {
    if need_val || self.is_included(AstKind2::IdentifierReference(node)) {
      let IdentifierReference { span, name, .. } = node;

      let reference = self.semantic.scoping().get_reference(node.reference_id());
      if let Some(symbol) = reference.symbol_id() {
        self.update_var_decl_state(symbol, false);
      }

      Some(self.ast.alloc_identifier_reference(*span, *name))
    } else {
      None
    }
  }

  pub fn transform_identifier_reference_as_key(
    &self,
    node: &'a IdentifierReference<'a>,
  ) -> PropertyKey<'a> {
    let IdentifierReference { span, name, .. } = node;
    self.ast.property_key_static_identifier(
      *span,
      self.transform_mangable_static_string(AstKind2::IdentifierReference(node), name),
    )
  }
}
