use oxc::{
  ast::ast::{
    ExportDefaultDeclaration, ExportDefaultDeclarationKind, ExportNamedDeclaration,
    ImportDeclaration, ImportDeclarationSpecifier, ImportDefaultSpecifier,
    ImportNamespaceSpecifier, ImportOrExportKind, ImportSpecifier, ModuleDeclaration,
    ModuleExportName, Statement,
  },
  span::Atom,
};

use crate::{
  Analyzer, ast::DeclarationKind, module::ExportedValue, transformer::Transformer,
  utils::ast::AstKind2,
};

impl<'a> Analyzer<'a> {
  pub fn declare_module_declaration(&mut self, node: &'a ModuleDeclaration<'a>) {
    let module = self.module_info_mut();
    match node {
      ModuleDeclaration::ImportDeclaration(node) => self.declare_import_declaration(node),
      ModuleDeclaration::ExportAllDeclaration(node) => {
        if let Some(exported) = &node.exported {
          // export * as exported from 'module'
          let dep = AstKind2::ExportAllDeclaration(node);
          let value = if let Some(module_id) =
            module.resolved(&node.source.value, node.with_clause.as_deref())
          {
            ExportedValue::Namespace(module_id, dep.into())
          } else {
            ExportedValue::Unknown(dep.into())
          };
          self.module_info_mut().named_exports.insert(exported.name(), value);
        } else {
          // export * from 'module'
          if let Some(module_id) = module.resolved(&node.source.value, node.with_clause.as_deref())
          {
            module.reexport_all.insert(module_id);
          } else {
            module.reexport_unknown = true;
          }
        }
      }
      ModuleDeclaration::ExportDefaultDeclaration(node) => {
        let dep = AstKind2::ExportDefaultDeclaration(node).into();
        let export = match &node.declaration {
          ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
            let value = self.declare_function(function, None);
            if let Some(id) = &function.id {
              ExportedValue::Variable(id.symbol_id(), dep)
            } else {
              ExportedValue::Value(Some(value), dep)
            }
          }
          ExportDefaultDeclarationKind::ClassDeclaration(class) if class.id.is_some() => {
            self.declare_class(class, None);
            ExportedValue::Variable(class.id.as_ref().unwrap().symbol_id(), dep)
          }
          _ => ExportedValue::Value(None, dep),
        };
        self.module_info_mut().named_exports.insert(Atom::from("default"), export);
      }
      ModuleDeclaration::ExportNamedDeclaration(node) => {
        if let Some(source) = &node.source {
          // export { ... } from 'module'
          if let Some(module_id) = module.resolved(&source.value, node.with_clause.as_deref()) {
            for specifier in &node.specifiers {
              let exported = specifier.exported.name();
              let local = specifier.local.name();
              module.named_exports.insert(
                exported,
                ExportedValue::ReExport(
                  module_id,
                  local,
                  AstKind2::ExportSpecifier(specifier).into(),
                ),
              );
            }
          } else {
            for specifier in &node.specifiers {
              let exported = specifier.exported.name();
              module.named_exports.insert(
                exported,
                ExportedValue::Unknown(AstKind2::ExportSpecifier(specifier).into()),
              );
            }
          }
        } else if let Some(declaration) = &node.declaration {
          // export let a = 1;
          self
            .declare_declaration(declaration, Some(AstKind2::ExportNamedDeclaration(node).into()));
        } else {
          // export { ... };
          for specifier in &node.specifiers {
            match &specifier.local {
              ModuleExportName::IdentifierReference(node) => {
                let dep = AstKind2::ExportSpecifier(specifier);
                let reference = self.semantic().scoping().get_reference(node.reference_id());
                if let Some(symbol) = reference.symbol_id() {
                  self
                    .module_info_mut()
                    .named_exports
                    .insert(specifier.exported.name(), ExportedValue::Variable(symbol, dep.into()));
                } else {
                  self.include(dep);
                }
              }
              _ => unreachable!(),
            }
          }
        }
      }
      _ => unreachable!(),
    }
  }

  fn declare_import_declaration(&mut self, node: &'a ImportDeclaration<'a>) {
    let Some(specifiers) = &node.specifiers else { return };
    let known = self.builtins.get_known_module(node.source.value.as_str());
    let resolved = self.module_info().resolved(&node.source.value, node.with_clause.as_deref());
    let host = node.phase.is_some() || crate::module::has_attributes(node.with_clause.as_deref());
    for specifier in specifiers {
      let local = specifier.local();
      self.declare_binding_identifier(local, None, DeclarationKind::Import);
      let value = if host {
        // Preserve host validation of even unused imported names.
        self.include(AstKind2::BindingIdentifier(local));
        self.factory.unknown
      } else if let Some(known) = known {
        match specifier {
          ImportDeclarationSpecifier::ImportDefaultSpecifier(_node) => known.default,
          ImportDeclarationSpecifier::ImportNamespaceSpecifier(_node) => known.namespace,
          ImportDeclarationSpecifier::ImportSpecifier(node) => {
            let key = self.factory.unmangable_string(match &node.imported {
              ModuleExportName::IdentifierName(identifier) => &identifier.name,
              ModuleExportName::IdentifierReference(identifier) => &identifier.name,
              ModuleExportName::StringLiteral(literal) => &literal.value,
            });
            known.namespace.get_property(self, self.factory.no_dep, key)
          }
        }
      } else {
        let imported = match specifier {
          ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => Some(Atom::from("default")),
          ImportDeclarationSpecifier::ImportSpecifier(node) => Some(node.imported.name()),
          ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => None,
        };
        if let Some(name) = imported {
          // Link without reading. Even an external binding can point back
          // into an evaluation cycle and be uninitialized on first access.
          let dep = AstKind2::BindingIdentifier(local).into();
          let link = match resolved {
            Some(id) => ExportedValue::ReExport(id, name, dep),
            None => ExportedValue::Unknown(dep),
          };
          self.module_info_mut().imports.insert(local.symbol_id(), link);
          continue;
        }
        resolved.map_or(self.factory.unknown, |id| self.modules.modules[id].module_object)
      };
      self.init_binding_identifier(local, DeclarationKind::Import, Some(value));
    }
  }

  pub fn init_module_declaration(&mut self, node0: &'a ModuleDeclaration<'a>) {
    match node0 {
      ModuleDeclaration::ImportDeclaration(_node) => {
        // Hoisted
      }
      ModuleDeclaration::ExportNamedDeclaration(node) => {
        if node.source.is_some() {
          return;
        }
        if let Some(declaration) = &node.declaration {
          self.init_declaration(declaration);
        }
      }
      ModuleDeclaration::ExportDefaultDeclaration(node) => {
        let value = match &node.declaration {
          ExportDefaultDeclarationKind::FunctionDeclaration(_) => return,
          ExportDefaultDeclarationKind::ClassDeclaration(class) if class.id.is_some() => {
            self.init_class(class);
            return;
          }
          ExportDefaultDeclarationKind::ClassDeclaration(class) => self.exec_class(class),
          node => self.exec_expression(node.to_expression()),
        };
        // `export default expr` evaluates once, unlike `export { x as default }`.
        if self.module_info().exports_included
          || self.is_included(AstKind2::ExportDefaultDeclaration(node))
        {
          self.include(value);
        }
        self.module_info_mut().named_exports.insert(
          Atom::from("default"),
          ExportedValue::Value(Some(value), AstKind2::ExportDefaultDeclaration(node).into()),
        );
      }
      ModuleDeclaration::ExportAllDeclaration(_node) => {}
      _ => unreachable!(),
    }
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_module_declaration(
    &self,
    node: &'a ModuleDeclaration<'a>,
  ) -> Option<Statement<'a>> {
    match node {
      ModuleDeclaration::ImportDeclaration(node) => {
        let ImportDeclaration { span, specifiers, source, with_clause, import_kind, phase } =
          node.as_ref();
        if let Some(specifiers) = specifiers {
          let mut transformed_specifiers = self.ast.vec();
          for specifier in specifiers {
            let specifier = match specifier {
              ImportDeclarationSpecifier::ImportSpecifier(node) => {
                let ImportSpecifier { span, local, imported, import_kind } = node.as_ref();
                self.transform_binding_identifier(local).map(|local| {
                  self.ast.import_declaration_specifier_import_specifier(
                    *span,
                    imported.clone(),
                    local,
                    *import_kind,
                  )
                })
              }
              ImportDeclarationSpecifier::ImportDefaultSpecifier(node) => {
                let ImportDefaultSpecifier { span, local } = node.as_ref();
                self.transform_binding_identifier(local).map(|local| {
                  self.ast.import_declaration_specifier_import_default_specifier(*span, local)
                })
              }
              ImportDeclarationSpecifier::ImportNamespaceSpecifier(node) => {
                let ImportNamespaceSpecifier { span, local } = node.as_ref();
                self.transform_binding_identifier(local).map(|local| {
                  self.ast.import_declaration_specifier_import_namespace_specifier(*span, local)
                })
              }
            };
            if let Some(specifier) = specifier {
              transformed_specifiers.push(specifier);
            }
          }
          Some(
            self
              .ast
              .module_declaration_import_declaration(
                *span,
                Some(transformed_specifiers),
                source.clone(),
                *phase,
                self.clone_node(with_clause),
                *import_kind,
              )
              .into(),
          )
        } else {
          Some(
            self
              .ast
              .module_declaration_import_declaration(
                *span,
                None,
                source.clone(),
                *phase,
                self.clone_node(with_clause),
                *import_kind,
              )
              .into(),
          )
        }
      }
      ModuleDeclaration::ExportNamedDeclaration(node) => {
        let ExportNamedDeclaration {
          span,
          declaration,
          specifiers,
          source,
          export_kind,
          with_clause,
        } = node.as_ref();
        if let Some(declaration) = declaration {
          let need_export = self.is_included(AstKind2::ExportNamedDeclaration(node));
          let declaration = self.transform_declaration(declaration)?;
          if need_export {
            Some(
              self
                .ast
                .module_declaration_export_named_declaration(
                  *span,
                  Some(declaration),
                  self.ast.vec(),
                  source.clone(),
                  *export_kind,
                  self.clone_node(with_clause),
                )
                .into(),
            )
          } else {
            Some(declaration.into())
          }
        } else {
          let mut transformed_specifiers = self.ast.vec();
          for specifier in specifiers {
            if self.is_included(AstKind2::ExportSpecifier(specifier)) {
              if let ModuleExportName::IdentifierReference(local) = &specifier.local
                && let Some(symbol) =
                  self.semantic.scoping().get_reference(local.reference_id()).symbol_id()
              {
                self.update_var_decl_state(symbol, false);
              }
              transformed_specifiers.push(self.clone_node(specifier));
            }
          }
          if transformed_specifiers.is_empty() {
            source.as_ref().map(|source| {
              self
                .ast
                .module_declaration_import_declaration(
                  *span,
                  None,
                  source.clone(),
                  None,
                  self.clone_node(with_clause),
                  ImportOrExportKind::Value,
                )
                .into()
            })
          } else {
            Some(
              self
                .ast
                .module_declaration_export_named_declaration(
                  *span,
                  None,
                  transformed_specifiers,
                  source.clone(),
                  *export_kind,
                  self.clone_node(with_clause),
                )
                .into(),
            )
          }
        }
      }
      ModuleDeclaration::ExportDefaultDeclaration(node) => {
        let ExportDefaultDeclaration { span, declaration } = node.as_ref();
        let declaration = match declaration {
          ExportDefaultDeclarationKind::FunctionDeclaration(node) => {
            ExportDefaultDeclarationKind::FunctionDeclaration(
              self.transform_function(node, true).unwrap(),
            )
          }
          ExportDefaultDeclarationKind::ClassDeclaration(node) => {
            ExportDefaultDeclarationKind::ClassDeclaration(
              self.transform_class(node, true).unwrap(),
            )
          }
          expr if !self.is_included(AstKind2::ExportDefaultDeclaration(node)) => {
            return self
              .transform_expression(expr.to_expression(), false)
              .map(|expr| self.ast.statement_expression(*span, expr));
          }
          node => self.transform_initializer(node.to_expression(), true).unwrap().into(),
        };
        Some(self.ast.module_declaration_export_default_declaration(*span, declaration).into())
      }
      ModuleDeclaration::ExportAllDeclaration(node) => {
        if node.exported.is_some() && !self.is_included(AstKind2::ExportAllDeclaration(node)) {
          // The dependency still evaluates when its namespace is unused.
          Some(
            self
              .ast
              .module_declaration_import_declaration(
                node.span,
                None,
                node.source.clone(),
                None,
                self.clone_node(&node.with_clause),
                ImportOrExportKind::Value,
              )
              .into(),
          )
        } else {
          Some(ModuleDeclaration::ExportAllDeclaration(self.clone_node(node)).into())
        }
      }
      _ => unreachable!(),
    }
  }
}
