use oxc::{
  allocator::{self, TakeIn},
  ast::{
    AstBuilder, AstKind, NONE,
    ast::{
      BinaryOperator, Expression, Function, NumberBase, Program, Statement, SwitchCase,
      VariableDeclarationKind,
    },
  },
  semantic::Scoping,
  span::{Atom, ContentEq, GetSpan, SPAN, Span},
};
use oxc_ast_visit::{Visit, VisitMut, walk, walk_mut};
use rustc_hash::FxHashMap;

use super::Transformer;
use crate::utils::ast::AstKind2;

/// A factory may see only the module's bindings and those created by the
/// returned function itself, including references in defaults and nested scopes.
struct Captures<'s> {
  scoping: &'s Scoping,
  span: Span,
  unsafe_to_move: bool,
}

impl<'a> Visit<'a> for Captures<'_> {
  fn enter_node(&mut self, node: AstKind<'a>) {
    match node {
      AstKind::IdentifierReference(id) => {
        let Some(reference) = id.reference_id.get() else {
          self.unsafe_to_move = true;
          return;
        };
        if let Some(symbol) = self.scoping.get_reference(reference).symbol_id()
          && self.scoping.symbol_scope_id(symbol) != self.scoping.root_scope_id()
          && !self.span.contains_inclusive(self.scoping.symbol_span(symbol))
        {
          self.unsafe_to_move = true;
        }
      }
      // Tagged templates cache a per-site object. Private names and JSX
      // factories may have lexical dependencies outside the symbol table.
      AstKind::TaggedTemplateExpression(_)
      | AstKind::PrivateIdentifier(_)
      | AstKind::JSXElement(_)
      | AstKind::JSXFragment(_) => self.unsafe_to_move = true,
      _ => {}
    }
  }
}

// Estimate distances in the retained AST. Comments and removed code must
// not make two adjacent copies look farther apart than a DEFLATE window.
pub(super) const WINDOW: usize = 32 * 1024;
// Small literals rarely pay for a call. Require at least four times that
// cost in distant copies before adding a dispatch case.
const MIN_SIZE: usize = 64;
const MIN_SAVINGS: usize = 4 * MIN_SIZE;

// A variant also pays for a conditional at each point of difference.
pub(super) const MIN_SHARED_BODY: usize = 4 * MIN_SAVINGS;
const MAX_VARIANT_BRANCHES: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Candidate {
  Exact(Span),
  Shape(Span),
}

struct Group<'a> {
  alternative: Option<&'a Expression<'a>>,
  first: &'a Expression<'a>,
  copies: Vec<Span>,
  end: usize,
  savings: usize,
}

#[derive(Default)]
struct Retained<'a> {
  position: usize,
  candidates: FxHashMap<Span, Candidate>,
  groups: FxHashMap<Candidate, Group<'a>>,
  inside: Option<Candidate>,
}

impl<'a> Visit<'a> for Retained<'a> {
  fn enter_node(&mut self, node: AstKind<'a>) {
    self.position += match node {
      AstKind::StringLiteral(s) => s.value.len() + 2,
      AstKind::RegExpLiteral(r) => r.span.size() as usize,
      _ => 2,
    };
  }

  fn visit_expression(&mut self, expr: &Expression<'a>) {
    if matches!(self.inside, Some(Candidate::Exact(_)))
      || !matches!(expr, Expression::FunctionExpression(_) | Expression::RegExpLiteral(_))
    {
      return walk::walk_expression(self, expr);
    }
    let Some(&key) = self.candidates.get(&expr.span()) else {
      return walk::walk_expression(self, expr);
    };
    // An approximate match may fail. Keep counting any exact copies
    // inside it until we know whether the enclosing body can be shared.
    if self.inside.is_some() && matches!(key, Candidate::Shape(_)) {
      return walk::walk_expression(self, expr);
    }
    let parent = self.inside.replace(key);
    let start = self.position;
    walk::walk_expression(self, expr);
    self.inside = parent;
    let size = self.position - start;
    if size < MIN_SIZE {
      return;
    }
    let first = self.alloc(expr);
    let group = self.groups.entry(key).or_insert_with(|| Group {
      first,
      alternative: None,
      copies: vec![expr.span()],
      end: self.position,
      savings: 0,
    });
    // Identical source can specialize differently during analysis.
    if group.first.span() != expr.span() && group.first.content_eq(expr) {
      group.copies.push(expr.span());
      if start >= group.end + WINDOW {
        group.savings += size;
        group.end = self.position;
      }
    } else if matches!(key, Candidate::Shape(_))
      && start >= group.end + WINDOW
      && size >= MIN_SHARED_BODY
    {
      group.alternative = Some(first);
    }
  }
}

pub(super) fn retained_size(expr: &Expression) -> usize {
  let mut retained = Retained::default();
  retained.visit_expression(expr);
  retained.position
}

struct Factory<'a> {
  ast: AstBuilder<'a>,
  name: Atom<'a>,
  copies: FxHashMap<Span, Span>,
  indices: FxHashMap<Span, usize>,
  cases: allocator::Vec<'a, SwitchCase<'a>>,
}

impl<'a> VisitMut<'a> for Factory<'a> {
  fn visit_expression(&mut self, expr: &mut Expression<'a>) {
    if matches!(expr, Expression::FunctionExpression(_) | Expression::RegExpLiteral(_))
      && let Some(&first) = self.copies.get(&expr.span())
    {
      let ast = self.ast;
      let index = *self.indices.entry(first).or_insert(self.cases.len());
      let number = || ast.expression_numeric_literal(SPAN, index as f64, None, NumberBase::Decimal);
      let call = ast.expression_call(
        expr.span(),
        ast.expression_identifier(SPAN, self.name),
        NONE,
        ast.vec1(number().into()),
        false,
      );
      let original = std::mem::replace(expr, call);
      if index == self.cases.len() {
        let ret = ast.statement_return(SPAN, Some(original));
        self.cases.push(ast.switch_case(SPAN, Some(number()), ast.vec1(ret)));
      }
      return;
    }
    walk_mut::walk_expression(self, expr);
  }
}

impl<'a> Transformer<'a> {
  fn repeated_literals(&self, program: &Program<'a>) -> Retained<'a> {
    let scoping = self.semantic.scoping();
    let mut sources = FxHashMap::<&str, Vec<_>>::default();
    // Bound hashing and capture checks even on deeply nested expressions.
    let mut budget = program.source_text.len().saturating_mul(4);
    let nodes = self.semantic.nodes();
    let mut opaque_until = 0;
    let mut shapes = FxHashMap::default();
    let mut retained = Retained::default();
    for node in nodes.iter() {
      let span = match node.kind() {
        AstKind::RegExpLiteral(r) => r.span,
        AstKind::Function(f) if self.is_included(AstKind2::FunctionNoShake(f)) => {
          opaque_until = opaque_until.max(f.span.end);
          continue;
        }
        AstKind::Function(f) => f.span,
        _ => continue,
      };
      if span.start < opaque_until || span.size() < MIN_SIZE as u32 {
        continue;
      }
      let Some(rest) = budget.checked_sub(span.size() as usize) else { break };
      budget = rest;
      if let AstKind::Function(f) = node.kind() {
        // Avoid inferred names and preserve the original receiver semantics.
        let mut parent = nodes.parent_id(node.id());
        while matches!(nodes.kind(parent), AstKind::ParenthesizedExpression(_)) {
          parent = nodes.parent_id(parent);
        }
        match nodes.kind(parent) {
          AstKind::CallExpression(c) if !c.callee.span().contains_inclusive(span) => {}
          AstKind::NewExpression(c) if !c.callee.span().contains_inclusive(span) => {}
          AstKind::ArrayExpression(_) => {}
          AstKind::AssignmentExpression(a)
            if a.left.is_member_expression() && a.right.span().contains_inclusive(span) => {}
          _ => continue,
        }
        let mut check = Captures { scoping, span, unsafe_to_move: false };
        check.visit_function(f, scoping.scope_flags(f.scope_id()));
        if check.unsafe_to_move {
          continue;
        }
        // Screen large functions by their final statement and arity.
        // Exact matches below take priority over tentative pairs.
        if let Some(key) = function_shape(f, program.source_text) {
          let first = *shapes.entry(key).or_insert(span);
          if span.start >= first.end.saturating_add(WINDOW as u32) {
            retained.candidates.insert(first, Candidate::Shape(first));
            retained.candidates.insert(span, Candidate::Shape(first));
          }
        }
      }
      sources.entry(span.source_text(program.source_text)).or_default().push(span);
    }
    for spans in sources.values().filter(|s| s.len() > 1) {
      retained.candidates.extend(spans.iter().map(|&span| (span, Candidate::Exact(spans[0]))));
    }
    if !retained.candidates.is_empty() {
      retained.visit_program(program);
    }
    retained
  }

  pub(super) fn share_literals(&self, program: &mut Program<'a>) {
    if !self.config.advanced
      || !program.source_type.is_module()
      || program.span.size() < WINDOW as u32
      || self.semantic.scoping().root_scope_flags().contains_direct_eval()
    {
      return;
    }
    self.share_objects(program);
    self.group_index_pairs(program);
    self.pool_strings(program);
    self.group_initializers(program);
    self.group_numeric_tables(program);
    self.group_functions(program);
  }

  // Keep similarly generated module initializers within reach of the compressor.
  // A top-level IIFE runs at most once. Move only the function literal, leaving
  // its invocation, arguments, and all effects at the original site.
  fn group_initializers(&self, program: &mut Program<'a>) {
    // Leave synthetic helpers at the start, including pooled strings.
    let at = program.body.iter().take_while(|s| s.span() == SPAN).count();
    let mut groups = FxHashMap::<_, Vec<_>>::default();
    for stmt in &mut program.body[at..] {
      let Statement::VariableDeclaration(d) = stmt else { continue };
      for item in &mut d.declarations {
        let Some(Expression::CallExpression(call)) = &mut item.init else { continue };
        let Expression::FunctionExpression(f) = call.callee.without_parentheses() else { continue };
        if let Some(key) = function_shape(f, program.source_text) {
          groups.entry(key).or_default().push(&mut call.callee);
        }
      }
    }
    // Keep groups in source order regardless of the map's iteration order.
    let mut groups: Vec<_> = groups.into_values().filter(|g| g.len() >= 4).collect();
    groups.sort_unstable_by_key(|g| g[0].span().start);
    let ast = self.ast;
    let kind = VariableDeclarationKind::Const;
    let mut declarations = ast.vec();
    for mut group in groups {
      if !group
        .windows(2)
        .any(|p| p[1].span().start.saturating_sub(p[0].span().end) >= WINDOW as u32)
      {
        continue;
      }
      // Smaller functions can share a compression window more easily.
      group.sort_by_key(|f| f.span().size());
      for callee in group {
        let name = self.reserve_generated_name("__init");
        let reference = ast.expression_identifier(callee.span(), name);
        let function = std::mem::replace(callee, reference);
        // A direct assignment would give an anonymous function an inferred name.
        let init = ast.expression_sequence(
          SPAN,
          ast.vec_from_array([self.build_unused_expression(SPAN), function]),
        );
        declarations.push(ast.variable_declarator(
          SPAN,
          kind,
          ast.binding_pattern_binding_identifier(SPAN, name),
          NONE,
          Some(init),
          false,
        ));
      }
    }
    if !declarations.is_empty() {
      let decl = ast.declaration_variable(SPAN, kind, declarations, false);
      program.body.insert(at, Statement::from(decl));
    }
  }

  fn share_objects(&self, program: &mut Program<'a>) {
    let mut copies = FxHashMap::default();
    let mut pairs = Vec::new();
    for group in self.repeated_literals(program).groups.into_values() {
      if group.savings >= MIN_SAVINGS {
        copies.extend(group.copies.into_iter().map(|span| (span, group.first.span())));
      } else if let (Expression::FunctionExpression(a), Some(Expression::FunctionExpression(b))) =
        (group.first, group.alternative)
      {
        pairs.push((a, b));
      }
    }
    if copies.is_empty() && pairs.is_empty() {
      return;
    }
    // A hoisted declaration also works in module cycles. Each use still
    // creates a fresh object with its own prototype or RegExp state.
    let name = self.reserve_generated_name("__create");
    let param = self.reserve_generated_name("__which");
    let ast = self.ast;
    let mut factory =
      Factory { ast, name, copies, indices: FxHashMap::default(), cases: ast.vec() };
    // Reserve adjacent cases so both calls create a fresh copy of the
    // same body. Their case number selects the differing statements.
    pairs.sort_unstable_by_key(|(a, _)| a.span.start);
    for (a, b) in pairs {
      let index = factory.cases.len();
      if let Some(function) = self.join_variants(param, index, a, b) {
        let id =
          |i| Some(ast.expression_numeric_literal(SPAN, i as f64, None, NumberBase::Decimal));
        for (span, n) in [(a.span, index), (b.span, index + 1)] {
          factory.copies.insert(span, span);
          factory.indices.insert(span, n);
        }
        let ret = ast.statement_return(SPAN, Some(function));
        factory.cases.push(ast.switch_case(SPAN, id(index), ast.vec()));
        factory.cases.push(ast.switch_case(SPAN, id(index + 1), ast.vec1(ret)));
      }
    }
    if factory.copies.is_empty() {
      return;
    }
    factory.visit_program(program);
    let switch = ast.statement_switch(SPAN, ast.expression_identifier(SPAN, param), factory.cases);
    program.body.push(self.build_unary_helper(name, param, switch));
  }

  fn join_variants(
    &self,
    param: Atom<'a>,
    index: usize,
    a: &Function<'a>,
    b: &Function<'a>,
  ) -> Option<Expression<'a>> {
    if !same_signature(a, b) {
      return None;
    }
    let mut shared = Retained::default();
    let mut differences = Vec::new();
    let left = &a.body.as_ref()?.statements;
    let right = &b.body.as_ref()?.statements;
    if left.len() != right.len() {
      return None;
    }
    for (i, (x, y)) in left.iter().zip(right).enumerate() {
      if x.content_eq(y) {
        if shared.position < MIN_SHARED_BODY {
          shared.visit_statement(x);
        }
      } else {
        differences.push((i, y));
        if differences.len() > MAX_VARIANT_BRANCHES {
          return None;
        }
      }
    }
    if shared.position < MIN_SHARED_BODY || differences.is_empty() {
      return None;
    }
    let ast = self.ast;
    let choose = |x, y| {
      let test = ast.expression_binary(
        SPAN,
        ast.expression_identifier(SPAN, param),
        BinaryOperator::StrictEquality,
        ast.expression_numeric_literal(SPAN, index as f64, None, NumberBase::Decimal),
      );
      ast.statement_if(SPAN, test, x, Some(y))
    };
    let mut result = self.clone_node(a);
    // Keep the same bindings in each scope. A local function stays hoisted,
    // selecting a body only when that function is actually called.
    for (i, y) in differences {
      let x = &mut result.body.as_mut()?.statements[i];
      match (&mut *x, y) {
        (Statement::ExpressionStatement(_), Statement::ExpressionStatement(_)) => {}
        (Statement::VariableDeclaration(u), Statement::VariableDeclaration(v))
          if u.kind == VariableDeclarationKind::Var
            && u.kind == v.kind
            && u.declarations.len() == 1
            && v.declarations.len() == 1
            && u.declarations[0].id.get_identifier_name().is_some()
            && u.declarations[0].id.content_eq(&v.declarations[0].id) => {}
        (Statement::FunctionDeclaration(u), Statement::FunctionDeclaration(v))
          if same_signature(u, v) =>
        {
          let left = &mut u.body.as_mut()?.statements;
          let right = &v.body.as_ref()?.statements;
          if !left.iter().chain(right).all(|s| matches!(s, Statement::ExpressionStatement(_))) {
            return None;
          }
          let block = ast.statement_block(SPAN, left.take_in(ast));
          left.push(choose(block, ast.statement_block(SPAN, self.clone_node(right))));
          continue;
        }
        _ => return None,
      }
      *x = choose(x.take_in(ast), self.clone_node(y));
    }
    Some(Expression::FunctionExpression(ast.alloc(result)))
  }
}

fn function_shape<'s>(f: &Function, source: &'s str) -> Option<(usize, usize, &'s str)> {
  let statements = &f.body.as_ref()?.statements;
  if f.span.size() < MIN_SHARED_BODY as u32 || statements.len() < 4 {
    return None;
  }
  Some((f.params.items.len(), statements.len(), statements.last()?.span().source_text(source)))
}

fn same_signature(a: &Function, b: &Function) -> bool {
  a.id.content_eq(&b.id)
    && a.params.content_eq(&b.params)
    && a.pure == b.pure
    && a.pife == b.pife
    && [a, b].iter().all(|f| {
      !f.r#async
        && !f.generator
        && !f.declare
        && f.type_parameters.is_none()
        && f.this_param.is_none()
        && f.return_type.is_none()
        && f.body.as_ref().is_some_and(|b| b.directives.is_empty())
    })
}
