use std::{
  fmt,
  hash::{Hash, Hasher},
  sync::atomic::{AtomicUsize, Ordering},
};

use oxc::span::{GetSpan, Span};
use rustc_hash::FxHashSet;

use crate::{
  analyzer::Analyzer,
  ast::{AstKind2, AstKindTag},
  dep::CustomDepTrait,
  transformer::Transformer,
};

#[derive(Clone, Copy)]
pub struct DepAtom {
  identity: (AstKindTag, usize),
  // Function statistics can outlive the AST arena.
  span: Span,
}

impl fmt::Debug for DepAtom {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self.identity {
      (AstKindTag::Index, index) => write!(f, "Index({index})"),
      (kind, _) => write!(f, "{kind:?}({}-{})", self.span.start, self.span.end),
    }
  }
}

impl DepAtom {
  pub fn placeholder() -> Self {
    AstKind2::ENVIRONMENT.into()
  }

  pub(crate) fn kind(self) -> AstKindTag {
    self.identity.0
  }
}

impl<'a> CustomDepTrait<'a> for DepAtom {
  fn include(&self, analyzer: &mut Analyzer<'a>) {
    analyzer.include_atom(*self);
  }
}

impl From<AstKind2<'_>> for DepAtom {
  fn from(node: AstKind2<'_>) -> Self {
    Self { identity: node.identity(), span: node.span() }
  }
}

impl GetSpan for DepAtom {
  fn span(&self) -> Span {
    self.span
  }
}

impl PartialEq for DepAtom {
  fn eq(&self, other: &Self) -> bool {
    self.identity == other.identity
  }
}

impl Eq for DepAtom {}

impl Hash for DepAtom {
  fn hash<H: Hasher>(&self, state: &mut H) {
    self.identity.hash(state);
  }
}

static COUNTER: AtomicUsize = AtomicUsize::new(1);

impl DepAtom {
  pub fn from_counter() -> Self {
    AstKind2::Index(COUNTER.fetch_add(1, Ordering::Relaxed)).into()
  }
}

pub struct IncludedAtoms(FxHashSet<DepAtom>);

impl Default for IncludedAtoms {
  fn default() -> Self {
    Self(FxHashSet::from_iter([AstKind2::ENVIRONMENT.into()]))
  }
}

impl IncludedAtoms {
  pub fn include_atom(&mut self, dep: impl Into<DepAtom>) {
    self.0.insert(dep.into());
  }

  pub fn is_included(&self, dep: impl Into<DepAtom>) -> bool {
    self.0.contains(&dep.into())
  }
}

impl Analyzer<'_> {
  pub fn include_atom(&mut self, dep: impl Into<DepAtom>) {
    if self.config.advanced {
      self.included_atoms.include_atom(dep);
    }
  }

  pub fn is_included(&self, dep: impl Into<DepAtom>) -> bool {
    if !self.config.advanced {
      return true;
    }
    self.included_atoms.is_included(dep)
  }
}

impl Transformer<'_> {
  pub fn is_included(&self, dep: impl Into<DepAtom>) -> bool {
    if !self.config.advanced {
      return true;
    }
    self.included_atoms.is_included(dep)
  }
}

#[cfg(test)]
mod tests {
  use oxc::{
    allocator::{Allocator, Vec},
    ast::AstBuilder,
  };

  use super::*;

  #[test]
  fn node_identity_and_diagnostics() {
    let span = Span::new(10, 20);
    let atom = {
      let allocator = Allocator::default();
      let ast = AstBuilder::new(&allocator);
      let first = ast.alloc_block_statement(span, Vec::new_in(&allocator));
      let second = ast.alloc_block_statement(span, Vec::new_in(&allocator));

      let atoms = FxHashSet::from_iter([
        DepAtom::from(AstKind2::BlockStatement(&first)),
        DepAtom::from(AstKind2::FinallyClause(&first)),
        DepAtom::from(AstKind2::BlockStatement(&second)),
      ]);
      let atom = DepAtom::from(AstKind2::BlockStatement(&first));
      assert!(atoms.contains(&atom));
      assert_eq!(atoms.len(), 3);
      atom
    };

    assert_eq!(atom.span(), span);
    assert_eq!(format!("{atom:?}"), "BlockStatement(10-20)");
  }
}
