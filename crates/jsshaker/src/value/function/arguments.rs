use oxc::{
  allocator,
  ast::{AstKind, ast::Expression},
};

use crate::{
  analyzer::Analyzer,
  builtin_string,
  dep::{CustomDepTrait, Dep},
  entity::Entity,
  value::{TypeofResult, array::MAX_TRACKED_ARRAY_LENGTH},
};

#[derive(Debug, Clone, Copy)]
pub struct ArgumentsValue<'a> {
  pub elements: &'a [Entity<'a>],
  pub rest: Option<Entity<'a>>,
  // Only an unmodified argument list has a one-to-one syntax mapping.
  pub(crate) source: Option<&'a crate::ast::Arguments<'a>>,
}

impl<'a> CustomDepTrait<'a> for ArgumentsValue<'a> {
  fn include(&self, analyzer: &mut Analyzer<'a>) {
    analyzer.with_deferred_calls(|analyzer| analyzer.include((self.elements, self.rest)));
  }
}

impl<'a> ArgumentsValue<'a> {
  // Only call-site summaries distinguish the defaulted suffix. A
  // function-wide summary can see different arguments at the next call.
  pub(crate) fn trailing_undefined(&self) -> usize {
    if self.source.is_none() {
      return 0;
    }
    self.elements.iter().rev().take_while(|arg| arg.test_is_undefined() == Some(true)).count()
  }

  // A directly supplied dense literal creates a fresh array on every call.
  // Its length is fixed at entry, even when all its elements vary.
  pub(crate) fn literal_array_len(&self, index: usize) -> Option<usize> {
    use oxc::ast::ast::ArrayExpressionElement;
    let Expression::ArrayExpression(array) = self.source?.get(index)?.to_expression() else {
      return None;
    };
    let len = array.elements.len();
    (len <= MAX_TRACKED_ARRAY_LENGTH
      && array.elements.iter().all(ArrayExpressionElement::is_expression))
    .then_some(len)
  }

  pub(crate) fn is_literal(&self, analyzer: &Analyzer<'a>, index: usize) -> bool {
    let Some(args) = self.source else { return false };
    let mut expr = args[index].to_expression();
    if let Expression::Identifier(id) = expr {
      // A const initializer can still differ between activations. Only
      // follow a simple binding to a primitive literal in the source.
      let semantic = analyzer.semantic();
      let Some(symbol) = semantic.scoping().get_reference(id.reference_id()).symbol_id() else {
        return false;
      };
      let AstKind::VariableDeclarator(decl) = semantic.symbol_declaration(symbol).kind() else {
        return false;
      };
      if !decl.kind.is_const() || !decl.id.is_binding_identifier() {
        return false;
      }
      let Some(init) = &decl.init else { return false };
      expr = init;
    }
    expr.is_literal() && !matches!(expr, Expression::RegExpLiteral(_))
  }

  pub fn unknown_mutate(&self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) {
    for entity in self.elements {
      entity.unknown_mutate(analyzer, dep);
    }
    if let Some(rest) = self.rest {
      rest.unknown_mutate(analyzer, dep);
    }
  }

  pub fn get_last_shallow_dep(&self, analyzer: &mut Analyzer<'a>) -> Dep<'a> {
    if let Some(e) = self.rest {
      return e.get_shallow_dep(analyzer.factory);
    }
    if let Some(e) = self.elements.last() {
      return e.get_shallow_dep(analyzer.factory);
    }
    analyzer.factory.no_dep
  }

  pub fn get(&self, analyzer: &mut Analyzer<'a>, nth: usize) -> Entity<'a> {
    if nth < self.elements.len() {
      self.elements[nth]
    } else {
      // A spread may finish before any particular argument position.
      analyzer.factory.optional_union(analyzer.factory.undefined, self.rest)
    }
  }

  pub fn split_at(
    &self,
    analyzer: &mut Analyzer<'a>,
    mid: usize,
  ) -> (Vec<Entity<'a>>, ArgumentsValue<'a>) {
    if mid <= self.elements.len() {
      let (left, right) = self.elements.split_at(mid);
      (left.to_vec(), analyzer.factory.arguments(right, self.rest))
    } else {
      let mut left = self.elements.to_vec();
      left.resize(mid, self.get(analyzer, self.elements.len()));
      (left, analyzer.factory.arguments(&[], self.rest))
    }
  }

  // apply reads length once, then every index in order, even if the
  // callee ignores an argument. It does not consult Symbol.iterator.
  pub(crate) fn from_array_like(
    analyzer: &mut Analyzer<'a>,
    value: Entity<'a>,
    dep: Dep<'a>,
  ) -> Option<(Self, Dep<'a>)> {
    let factory = analyzer.factory;
    let dep = factory.dep((dep, value.get_shallow_dep(factory)));
    match value.test_nullish() {
      Some(true) => return Some((factory.empty_arguments, dep)),
      Some(false)
        if (TypeofResult::Object | TypeofResult::Function).contains(value.test_typeof()) => {}
      _ => return None,
    }
    let length = value.get_property(analyzer, dep, builtin_string!("length"));
    // The saturating cast maps negative values and NaN to zero. Larger
    // lengths fall back to a runtime call instead of allocating an unbounded list.
    let count = length.get_literal(analyzer)?.to_number()?.0 as usize;
    if count > MAX_TRACKED_ARRAY_LENGTH {
      return None;
    }
    // A numeric string must keep its spelling when the call survives.
    let dep = factory.dep((dep, length));
    let mut elements = allocator::Vec::with_capacity_in(count, analyzer.allocator);
    for i in 0..count {
      let key = factory.unmangable_string(i.to_string());
      elements.push(value.get_property(analyzer, dep, key));
    }
    Some((factory.arguments(elements.into_bump_slice(), None), dep))
  }

  pub fn from_concatenate(
    analyzer: &mut Analyzer<'a>,
    args1: ArgumentsValue<'a>,
    args2: ArgumentsValue<'a>,
  ) -> ArgumentsValue<'a> {
    if args2.elements.is_empty() {
      analyzer.factory.arguments(
        args1.elements,
        match (args1.rest, args2.rest) {
          (Some(r1), Some(r2)) => Some(analyzer.factory.union((r1, r2))),
          (Some(r1), None) => Some(r1),
          (None, Some(r2)) => Some(r2),
          (None, None) => None,
        },
      )
    } else if let Some(rest1) = args1.rest {
      let mut rest = analyzer.factory.vec();
      rest.push(rest1);
      for elem in args2.elements {
        rest.push(*elem);
      }
      if let Some(rest2) = args2.rest {
        rest.push(rest2);
      }
      analyzer.factory.arguments(args1.elements, Some(analyzer.factory.union(rest)))
    } else {
      let mut new_elements = analyzer.factory.vec();
      new_elements.extend_from_slice(args1.elements);
      new_elements.extend_from_slice(args2.elements);
      analyzer.factory.arguments(new_elements.into_bump_slice(), args2.rest)
    }
  }
}

impl<'a> crate::analyzer::Factory<'a> {
  pub fn arguments(
    &self,
    elements: &'a [Entity<'a>],
    rest: Option<Entity<'a>>,
  ) -> ArgumentsValue<'a> {
    ArgumentsValue { elements, rest, source: None }
  }
}
