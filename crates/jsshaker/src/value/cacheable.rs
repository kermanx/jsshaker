use oxc::{allocator, semantic::SymbolId};

use crate::{
  entity::Entity,
  mangling::MangleAtom,
  module::ModuleId,
  utils::{CalleeInstanceId, skip_hash_eq::SkipHashEq},
  value::{ObjectId, primitive::PrimitiveValue},
};

use super::LiteralValue;

#[derive(Debug, PartialEq, Eq, Hash)]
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

  Union(allocator::Vec<'a, (Cacheable<'a>, SkipHashEq<Entity<'a>>)>),
}

impl<'a> Cacheable<'a> {
  /// References allocated before the call can be shared across hits. New symbols
  /// and closures (including those created in nested calls) have fresh identities.
  pub fn is_copyable(&self, first_function: CalleeInstanceId, first_symbol: SymbolId) -> bool {
    match self {
      Self::Array(_) | Self::Object(_) => false,
      Self::Function(id) => *id < first_function,
      Self::Literal(LiteralValue::Symbol(id)) => *id < first_symbol,
      Self::Union(u) => u.iter().all(|(c, _)| c.is_copyable(first_function, first_symbol)),
      _ => true,
    }
  }

  pub fn is_compatible(&self, other: &Cacheable<'a>) -> bool {
    match (self, other) {
      (Cacheable::Unknown, _) | (_, Cacheable::Never) => true,

      (Cacheable::Primitive(PrimitiveValue::Mixed), Cacheable::Primitive(_)) => true,
      (Cacheable::Primitive(p), Cacheable::Literal(l)) => p.is_compatible(l),

      (c1, Cacheable::Union(u2)) => u2.iter().all(|(c2, _)| c1.is_compatible(c2)),
      (Cacheable::Union(u1), c2) => u1.iter().any(|(c1, _)| c1.is_compatible(c2)),

      (v1, v2) => v1 == v2,
    }
  }
}
