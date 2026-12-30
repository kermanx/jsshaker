use oxc::{
  allocator,
  ast::{
    AstBuilder, AstKind, NONE,
    ast::{Expression, NumberBase, Program, SwitchCase},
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

struct Group<'a> {
  first: &'a Expression<'a>,
  copies: Vec<Span>,
  end: usize,
  savings: usize,
}

#[derive(Default)]
struct Retained<'a> {
  position: usize,
  candidates: FxHashMap<Span, Span>,
  groups: FxHashMap<Span, Group<'a>>,
  inside: bool,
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
    if self.inside
      || !matches!(expr, Expression::FunctionExpression(_) | Expression::RegExpLiteral(_))
    {
      return walk::walk_expression(self, expr);
    }
    let Some(&key) = self.candidates.get(&expr.span()) else {
      return walk::walk_expression(self, expr);
    };
    // Count only outermost copies. A factory for an enclosing function
    // could otherwise leave a nested factory with only one user.
    self.inside = true;
    let start = self.position;
    walk::walk_expression(self, expr);
    self.inside = false;
    let size = self.position - start;
    if size < MIN_SIZE {
      return;
    }
    let first = self.alloc(expr);
    let group = self.groups.entry(key).or_insert_with(|| Group {
      first,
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
    }
  }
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
  fn repeated_literals(&self, program: &Program<'a>) -> FxHashMap<Span, Span> {
    let scoping = self.semantic.scoping();
    let mut sources = FxHashMap::<&str, Vec<_>>::default();
    // Bound hashing and capture checks even on deeply nested expressions.
    let mut budget = program.source_text.len().saturating_mul(4);
    let nodes = self.semantic.nodes();
    let mut opaque_until = 0;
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
      }
      sources.entry(span.source_text(program.source_text)).or_default().push(span);
    }
    let mut retained = Retained::default();
    for spans in sources.values().filter(|s| s.len() > 1) {
      retained.candidates.extend(spans.iter().map(|&span| (span, spans[0])));
    }
    if !retained.candidates.is_empty() {
      retained.visit_program(program);
    }
    // Amortize the dispatch, calls and case labels over distant copies.
    let mut copies = FxHashMap::default();
    for group in retained.groups.into_values().filter(|g| g.savings >= MIN_SAVINGS) {
      copies.extend(group.copies.into_iter().map(|span| (span, group.first.span())));
    }
    copies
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
    self.pool_strings(program);
  }

  fn share_objects(&self, program: &mut Program<'a>) {
    let copies = self.repeated_literals(program);
    if copies.is_empty() {
      return;
    }
    // A hoisted declaration also works in module cycles. Each use still
    // creates a fresh object with its own prototype or RegExp state.
    let name = self.reserve_generated_name("__create");
    let param = self.reserve_generated_name("__which");
    let ast = self.ast;
    let mut factory =
      Factory { ast, name, copies, indices: FxHashMap::default(), cases: ast.vec() };
    factory.visit_program(program);
    let switch = ast.statement_switch(SPAN, ast.expression_identifier(SPAN, param), factory.cases);
    program.body.push(self.build_unary_helper(name, param, switch));
  }
}
