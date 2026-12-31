use super::Transformer;
use oxc::{
  ast::{AstKind, ast::*},
  span::Atom,
};
use oxc_ast_visit::{Visit, VisitMut, walk};
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Default)]
struct Uses<'a, 's> {
  hoisted: FxHashMap<Atom<'a>, &'s Statement<'a>>,
  pending: Vec<&'s Statement<'a>>,
  exposed: FxHashSet<Atom<'a>>,
  writes: FxHashMap<Atom<'a>, usize>,
  jsx: bool,
}

impl<'a, 's> Uses<'a, 's> {
  fn new(program: &'s Program<'a>) -> Self {
    let mut uses = Self::default();
    for stmt in &program.body {
      if let Statement::FunctionDeclaration(f) = stmt
        && let Some(id) = &f.id
      {
        uses.hoisted.insert(id.name, stmt);
      }
    }
    uses
  }

  fn expose(&mut self, name: Atom<'a>) {
    if self.exposed.insert(name)
      && let Some(function) = self.hoisted.remove(&name)
    {
      self.pending.push(function);
    }
  }

  fn visit_pending(&mut self) {
    while let Some(f) = self.pending.pop() {
      self.visit_statement(f);
    }
  }
}

impl<'a> Visit<'a> for Uses<'a, '_> {
  fn enter_node(&mut self, node: AstKind<'a>) {
    match node {
      AstKind::IdentifierReference(id) => self.expose(id.name),
      AstKind::BindingIdentifier(id) => *self.writes.entry(id.name).or_default() += 1,
      AstKind::AssignmentTargetPropertyIdentifier(p) => {
        *self.writes.entry(p.binding.name).or_default() += 1;
      }
      // Renaming a component to a lowercase tag changes its meaning.
      AstKind::JSXElement(_) | AstKind::JSXFragment(_) => self.jsx = true,
      _ => {}
    }
  }

  fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
    if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target {
      *self.writes.entry(id.name).or_default() += 1;
    }
    walk::walk_simple_assignment_target(self, target);
  }
}

// In a cycle, another module can call a hoisted export before this module
// initializes any constants. Follow all references in these functions,
// including parameter defaults and nested closures. Counting shadowed names
// as references can only keep extra declarations out of the pool.
pub(super) fn early_functions<'a>(program: &Program<'a>) -> Option<FxHashSet<Atom<'a>>> {
  let mut uses = Uses::new(program);
  for stmt in &program.body {
    match stmt {
      Statement::ExportDefaultDeclaration(d)
        if matches!(d.declaration, ExportDefaultDeclarationKind::FunctionDeclaration(_)) =>
      {
        uses.visit_statement(stmt)
      }
      Statement::ExportNamedDeclaration(d) if d.source.is_none() => {
        if matches!(d.declaration, Some(Declaration::FunctionDeclaration(_))) {
          uses.visit_statement(stmt);
        }
        for specifier in &d.specifiers {
          uses.expose(specifier.local.name());
        }
      }
      _ => {}
    }
  }
  uses.visit_pending();
  (!uses.jsx).then_some(uses.exposed)
}

#[derive(Default)]
struct Aliases<'a>(FxHashMap<Atom<'a>, Atom<'a>>);

impl<'a> VisitMut<'a> for Aliases<'a> {
  fn visit_identifier_reference(&mut self, id: &mut IdentifierReference<'a>) {
    if let Some(name) = self.0.get(&id.name) {
      id.name = *name;
    }
  }
}

impl<'a> Transformer<'a> {
  // Copy propagation on the retained AST of a self-contained module. A script
  // may publish globals, and cycles can expose exports before initialization.
  pub(super) fn forward_aliases(&self, program: &mut Program<'a>) {
    if !self.config.advanced
      || !program.source_type.is_module()
      || self.semantic.scoping().root_scope_flags().contains_direct_eval()
      || program.body.iter().any(Statement::is_module_declaration)
    {
      return;
    }

    let mut uses = Uses::new(program);
    let mut ready: FxHashSet<_> = uses.hoisted.keys().copied().collect();

    // Treat every reference as an immediate escape, even inside a closure.
    // Process each hoisted function (including defaults) when first exposed.
    let mut copies = vec![];
    for stmt in &program.body {
      if matches!(stmt, Statement::FunctionDeclaration(_)) {
        continue;
      }
      uses.visit_statement(stmt);
      uses.visit_pending();
      let Statement::VariableDeclaration(v) = stmt else { continue };
      ready.extend(v.declarations.iter().filter_map(|d| d.id.get_identifier_name()));
      let [d] = &v.declarations[..] else { continue };
      let BindingPattern::BindingIdentifier(id) = &d.id else { continue };
      let Some(init) = &d.init else { continue };
      if v.kind.is_using() || uses.exposed.contains(&id.name) || id.name == "__proto__" {
        // A renamed __proto__ shorthand can turn into a prototype setter.
        continue;
      }
      let (source, writes) = match init.without_parentheses() {
        Expression::Identifier(source) => (source.name, 1),
        Expression::SequenceExpression(seq) => {
          // var t; const copy = (t = value, effects, t);
          let [Expression::AssignmentExpression(store), _, .., Expression::Identifier(last)] =
            &seq.expressions[..]
          else {
            continue;
          };
          let AssignmentTarget::AssignmentTargetIdentifier(target) = &store.left else { continue };
          if store.operator != AssignmentOperator::Assign || target.name != last.name {
            continue;
          }
          (last.name, 2)
        }
        _ => continue,
      };
      if ready.contains(&source) {
        copies.push((id.name, source, writes));
      }
    }
    // Even an unreachable declaration can shadow the proposed name.
    for stmt in std::mem::take(&mut uses.hoisted).into_values() {
      uses.visit_statement(stmt);
    }
    if uses.jsx {
      return;
    }

    // Count all declarations as writes, even in nested scopes. This rules out
    // both shadowing and reassignment. A temporary permits its initial store.
    let mut aliases = Aliases::default();
    for (id, source, expected) in copies {
      if uses.writes.get(&id) == Some(&1) && uses.writes.get(&source) == Some(&expected) {
        aliases.0.insert(id, *aliases.0.get(&source).unwrap_or(&source));
      }
    }
    if aliases.0.is_empty() {
      return;
    }

    program.body.retain_mut(|stmt| {
      if let Statement::VariableDeclaration(v) = stmt
        && let [d] = &mut v.declarations[..]
        && let BindingPattern::BindingIdentifier(id) = &d.id
        && aliases.0.contains_key(&id.name)
      {
        // Keep the original assignment (including inferred names) and effects.
        let Some(Expression::SequenceExpression(mut seq)) =
          d.init.take().map(Expression::into_inner_expression)
        else {
          return false;
        };
        seq.expressions.pop();
        *stmt = self.ast.statement_expression(v.span, Expression::SequenceExpression(seq));
      }
      true
    });
    aliases.visit_program(program);
  }
}

// Include all nested writes and any declarations that could shadow a local.
pub(super) fn writes_in<'a>(body: &FunctionBody<'a>) -> FxHashMap<Atom<'a>, usize> {
  let mut uses = Uses::default();
  uses.visit_function_body(body);
  uses.writes
}
