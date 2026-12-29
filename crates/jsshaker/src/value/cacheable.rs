use std::hash::{BuildHasher, Hash, Hasher};

use oxc::semantic::SymbolId;
use rustc_hash::{FxBuildHasher, FxHashMap};

use crate::{
  entity::Entity,
  mangling::MangleAtom,
  module::ModuleId,
  utils::{CalleeInstanceId, skip_hash_eq::SkipHashEq},
  value::{ObjectId, primitive::PrimitiveValue},
};

use super::LiteralValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cacheable<'a> {
  Unknown,
  Never,

  // Function cache keys compare text. Union members also need their mangling identity.
  String(&'a str, SkipHashEq<Option<MangleAtom>>),
  Literal(LiteralValue<'a>),
  Primitive(PrimitiveValue),
  Object(ObjectId),
  Array(ObjectId),
  ModuleObject(ModuleId),
  Function(CalleeInstanceId),
  BuiltinFn(&'static str),

  Union(UnionKey<'a>),
}

/// The cache observes an unordered collection. Keep the entities in their
/// original order for evaluation. Distinct mangling atoms can project to the
/// same string, so compare multiplicities as well as membership.
#[derive(Debug, Clone, Copy)]
pub struct UnionKey<'a>(pub &'a [(Cacheable<'a>, SkipHashEq<Entity<'a>>)]);

impl PartialEq for UnionKey<'_> {
  fn eq(&self, other: &Self) -> bool {
    if self.0.len() != other.0.len() {
      return false;
    }
    let mut counts = FxHashMap::default();
    for ((left, _), (right, _)) in self.0.iter().zip(other.0) {
      if left != right {
        *counts.entry(left).or_insert(0isize) += 1;
        *counts.entry(right).or_insert(0isize) -= 1;
      }
    }
    counts.values().all(|&count| count == 0)
  }
}

impl Eq for UnionKey<'_> {}

impl Hash for UnionKey<'_> {
  fn hash<H: Hasher>(&self, state: &mut H) {
    self.0.len().hash(state);
    let sum =
      self.0.iter().fold(0u64, |sum, (key, _)| sum.wrapping_add(FxBuildHasher.hash_one(key)));
    sum.hash(state);
  }
}

impl<'a> Cacheable<'a> {
  /// References allocated before the call can be shared across hits. New symbols
  /// and closures (including those created in nested calls) have fresh identities.
  pub fn is_copyable(&self, first_function: CalleeInstanceId, first_symbol: SymbolId) -> bool {
    match self {
      Self::Array(_) | Self::Object(_) => false,
      Self::Function(id) => *id < first_function,
      Self::Literal(LiteralValue::Symbol(id)) => *id < first_symbol,
      Self::Union(UnionKey(u)) => {
        u.iter().all(|(c, _)| c.is_copyable(first_function, first_symbol))
      }
      _ => true,
    }
  }

  pub fn is_compatible(&self, other: &Cacheable<'a>) -> bool {
    match (self, other) {
      (Cacheable::Unknown, _) | (_, Cacheable::Never) => true,

      (Cacheable::Primitive(PrimitiveValue::Mixed), Cacheable::Primitive(_)) => true,
      (Cacheable::Primitive(p), Cacheable::Literal(l)) => p.is_compatible(l),

      (c1, Cacheable::Union(UnionKey(u2))) => u2.iter().all(|(c2, _)| c1.is_compatible(c2)),
      (Cacheable::Union(UnionKey(u1)), c2) => u1.iter().any(|(c1, _)| c1.is_compatible(c2)),

      (v1, v2) => v1 == v2,
    }
  }
}
