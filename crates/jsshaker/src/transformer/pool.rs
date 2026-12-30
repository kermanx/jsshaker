use super::{Transformer, share::WINDOW};
use oxc::{
  allocator::{TakeIn, Vec},
  ast::{AstType, NONE, ast::*},
  span::{Atom, SPAN},
};
use oxc_ast_visit::{VisitMut, walk_mut};
use rustc_hash::FxHashMap;

#[derive(Default)]
struct Uses<'a> {
  last: Option<usize>,
  distant: usize,
  saved: usize,
  name: Option<Atom<'a>>,
}

struct Strings<'a, 't> {
  transformer: &'t Transformer<'a>,
  uses: FxHashMap<Atom<'a>, Uses<'a>>,
  pos: usize,
  declarations: Option<Vec<'a, VariableDeclarator<'a>>>,
}

impl<'a> Strings<'a, '_> {
  fn reference(&mut self, value: Atom<'a>, overhead: usize) -> Option<Atom<'a>> {
    if value.len() < 4 {
      return None;
    }
    let Some(declarations) = &mut self.declarations else {
      let entry = self.uses.entry(value).or_default();
      if let Some(last) = entry.last {
        if self.pos > last + WINDOW {
          entry.distant += value.len();
          entry.last = Some(self.pos);
        }
      } else {
        entry.last = Some(self.pos);
      }
      entry.saved += value.len().saturating_sub(overhead);
      return None;
    };
    let entry = self.uses.get_mut(&value)?;
    Some(*entry.name.get_or_insert_with(|| {
      let ast = self.transformer.ast;
      let name = crate::mangling::get_mangled_name(declarations.len());
      let name = self.transformer.reserve_generated_name(&format!("${name}"));
      declarations.push(ast.variable_declarator(
        SPAN,
        VariableDeclarationKind::Const,
        ast.binding_pattern_binding_identifier(SPAN, name),
        NONE,
        Some(ast.expression_string_literal(SPAN, value, None)),
        false,
      ));
      name
    }))
  }
}

impl<'a> VisitMut<'a> for Strings<'a, '_> {
  fn enter_node(&mut self, _: AstType) {
    self.pos += 2;
  }
  fn visit_string_literal(&mut self, s: &mut StringLiteral<'a>) {
    self.pos += s.value.len() + 2;
  }
  // Static keys (including __proto__) and module/asset specifiers have
  // special syntax or are read directly by downstream build tools.
  fn visit_property_key(&mut self, _: &mut PropertyKey<'a>) {}
  fn visit_import_expression(&mut self, _: &mut ImportExpression<'a>) {}
  fn visit_call_expression(&mut self, c: &mut CallExpression<'a>) {
    if !c.callee.is_specific_id("require")
      && !c.callee.is_specific_member_access("require", "resolve")
    {
      walk_mut::walk_call_expression(self, c);
    }
  }
  fn visit_new_expression(&mut self, c: &mut NewExpression<'a>) {
    if !c.callee.is_specific_id("URL")
      && !c.callee.is_specific_id("Worker")
      && !c.callee.is_specific_id("SharedWorker")
    {
      walk_mut::walk_new_expression(self, c);
    }
  }
  fn visit_expression(&mut self, expr: &mut Expression<'a>) {
    if let Expression::StringLiteral(s) = expr
      && !s.lone_surrogates
      && let Some(name) = self.reference(s.value, 1)
    {
      *expr = self.transformer.ast.expression_identifier(s.span, name);
    } else {
      walk_mut::walk_expression(self, expr);
    }
  }
  fn visit_member_expression(&mut self, member: &mut MemberExpression<'a>) {
    walk_mut::walk_member_expression(self, member);
    if let MemberExpression::StaticMemberExpression(s) = member
      && !matches!(s.object, Expression::Super(_))
      && let Some(name) = self.reference(s.property.name, 4)
    {
      let ast = self.transformer.ast;
      let key = ast.expression_identifier(s.property.span, name);
      *member = ast.member_expression_computed(s.span, s.object.take_in(ast), key, s.optional);
    }
  }
}

impl<'a> Transformer<'a> {
  pub(super) fn pool_strings(&self, program: &mut Program<'a>) {
    // An import cycle can invoke an exported function before the first
    // declaration runs. Do not introduce a lexical dependency in such a module.
    let scoping = self.semantic.scoping();
    if program.body.iter().any(|stmt| match stmt {
      Statement::ExportDefaultDeclaration(d) => {
        matches!(d.declaration, ExportDefaultDeclarationKind::FunctionDeclaration(_))
      }
      Statement::ExportNamedDeclaration(d) if d.source.is_none() => {
        matches!(d.declaration, Some(Declaration::FunctionDeclaration(_)))
          || d.specifiers.iter().any(|s| {
            scoping
              .get_root_binding(s.local.name().as_str())
              .is_none_or(|id| scoping.symbol_flags(id).is_function())
          })
      }
      _ => false,
    }) {
      return;
    }
    let ast = self.ast;
    let mut strings =
      Strings { transformer: self, uses: FxHashMap::default(), pos: 0, declarations: None };
    strings.visit_program(program);
    // Require a raw size benefit after counting a three-character name
    // (plus brackets for members), and substantial reuse across windows.
    strings.uses.retain(|k, u| u.distant >= 32 && u.saved >= k.len() + 6);
    if strings.uses.values().map(|u| u.distant).sum::<usize>() < WINDOW {
      return;
    }
    strings.declarations = Some(ast.vec());
    strings.visit_program(program);
    let declarations = strings.declarations.unwrap();
    program.body.insert(
      0,
      Statement::from(ast.declaration_variable(
        SPAN,
        VariableDeclarationKind::Const,
        declarations,
        false,
      )),
    );
  }
}
