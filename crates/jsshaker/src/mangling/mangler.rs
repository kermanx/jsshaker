use oxc::{
  allocator::{self, Allocator},
  span::Atom,
};
use oxc_index::IndexVec;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
  analyzer::Factory,
  define_box_bump_idx,
  dep::DepAtom,
  utils::box_bump::BoxBump,
  value::{LiteralValue, Value},
};

use std::sync::Arc;

use super::{MangleAtom, utils::get_mangled_name};

oxc_index::define_index_type! {
  pub struct IdentityGroupId = u32;
  DISABLE_MAX_INDEX_CHECK = cfg!(not(debug_assertions));
}

type UniquenessGroup<'a> = (Vec<MangleAtom>, usize, FxHashSet<&'a str>);

define_box_bump_idx! {
  pub struct UniquenessGroupId for UniquenessGroup<'static>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UniquenessConstraint<'a> {
  Constant(&'a str),
  Group(UniquenessGroupId),
}

#[derive(Debug)]
pub enum AtomState<'a> {
  Constrained(&'a str, Option<IdentityGroupId>, allocator::HashSet<'a, UniquenessConstraint<'a>>),
  Constant(&'a str),
  Builtin,
}

impl<'a> AtomState<'a> {
  fn new(name: &'a str, allocator: &'a Allocator) -> Self {
    // Empty is the only falsy string. Every generated name is truthy,
    // even when no spelling or uniqueness constraint survives.
    if name.is_empty() {
      Self::Constant(name)
    } else {
      Self::Constrained(name, None, allocator::HashSet::new_in(allocator))
    }
  }
}

type UniquenessGroups<'a> = BoxBump<
  'a,
  UniquenessGroupId,
  (allocator::Vec<'a, MangleAtom>, usize, allocator::HashSet<'a, &'a str>),
>;

pub struct Mangler<'a> {
  pub enabled: bool,

  pub allocator: &'a Allocator,

  pub states: BoxBump<'a, MangleAtom, AtomState<'a>>,
  pub constant_nodes: FxHashMap<DepAtom, (Option<MangleAtom>, Value<'a>)>,
  pub object_groups: FxHashMap<DepAtom, UniquenessGroupId>,
  pub prototype_groups: FxHashMap<DepAtom, UniquenessGroupId>,

  /// (atoms, resolved_name)[]
  pub identity_groups: IndexVec<IdentityGroupId, (Vec<MangleAtom>, Option<&'a str>)>,
  /// (atoms, used_names, constant_names)[]
  pub uniqueness_groups: UniquenessGroups<'a>,

  pub stats: Option<Arc<super::ManglingStats>>,
}

impl<'a> Mangler<'a> {
  pub fn new(enabled: bool, factory: &mut Factory<'a>) -> Self {
    let allocator = factory.allocator;
    let states = BoxBump::new(allocator);
    Self {
      enabled,
      allocator,
      states,
      constant_nodes: FxHashMap::default(),
      object_groups: FxHashMap::default(),
      prototype_groups: FxHashMap::default(),
      identity_groups: IndexVec::new(),
      uniqueness_groups: BoxBump::new(allocator),
      stats: None,
    }
  }

  pub fn use_constant_node(&mut self, node: impl Into<DepAtom>, str: &'a Atom<'a>) -> Value<'a> {
    self
      .constant_nodes
      .entry(node.into())
      .or_insert_with(|| {
        let atom = self.states.alloc(AtomState::new(str, self.allocator));
        (Some(atom), self.allocator.alloc(LiteralValue::String(str, Some(atom))))
      })
      .1
  }

  pub fn new_object_group(&mut self) -> UniquenessGroupId {
    self.uniqueness_groups.alloc((
      allocator::Vec::new_in(self.allocator),
      0,
      allocator::HashSet::new_in(self.allocator),
    ))
  }

  pub fn use_object_group(&mut self, node: impl Into<DepAtom>) -> UniquenessGroupId {
    *self.object_groups.entry(node.into()).or_insert_with(|| {
      self.uniqueness_groups.alloc((
        allocator::Vec::new_in(self.allocator),
        0,
        allocator::HashSet::new_in(self.allocator),
      ))
    })
  }

  pub fn use_prototype_group(&mut self, node: impl Into<DepAtom>) -> UniquenessGroupId {
    *self.prototype_groups.entry(node.into()).or_insert_with(|| {
      self.uniqueness_groups.alloc((
        allocator::Vec::new_in(self.allocator),
        0,
        allocator::HashSet::new_in(self.allocator),
      ))
    })
  }

  pub fn new_atom(&self, str: &'a str) -> MangleAtom {
    self.states.alloc(AtomState::new(str, self.allocator))
  }

  pub fn new_constant_atom(&self, str: &'a str) -> MangleAtom {
    self.states.alloc(AtomState::Constant(str))
  }

  pub fn resolve(&mut self, atom: MangleAtom) -> Option<&'a str> {
    if !self.enabled {
      return None;
    }
    match &self.states[atom] {
      AtomState::Constrained(_, identity_group, uniq_constraints) => {
        let resolved = if let Some(identity_group) = identity_group {
          self.resolve_identity_group(*identity_group)
        } else if uniq_constraints.is_empty() {
          // This is quite weird, isn't it?
          "_"
        } else {
          resolve_unique_name(self.allocator, &mut self.uniqueness_groups, uniq_constraints)
        };
        self.states[atom] = AtomState::Constant(resolved);
        Some(resolved)
      }
      AtomState::Constant(name) => Some(*name),
      AtomState::Builtin => None,
    }
  }

  pub fn resolve_node(&mut self, node: impl Into<DepAtom>) -> Option<&'a str> {
    if let Some(atom) = self.constant_nodes.get(&node.into()).and_then(|&(a, _)| a) {
      self.resolve(atom)
    } else {
      None
    }
  }

  fn resolve_identity_group(&mut self, id: IdentityGroupId) -> &'a str {
    let Mangler { identity_groups, uniqueness_groups, states, .. } = self;
    let (atoms, resolved_name) = &mut identity_groups[id];
    resolved_name.get_or_insert_with(|| {
      let mut uniq_constraints = FxHashSet::default();
      let mut constant = None;
      for atom in atoms {
        match &states[*atom] {
          AtomState::Constrained(_, _, uniq_groups) => {
            uniq_constraints.extend(uniq_groups);
          }
          AtomState::Constant(s) => constant = Some(*s),
          AtomState::Builtin => {}
        }
      }
      if let Some(constant) = constant {
        for c in uniq_constraints {
          if let UniquenessConstraint::Group(group) = c {
            uniqueness_groups[group].2.insert(constant);
          }
        }
        return constant;
      }
      resolve_unique_name(self.allocator, uniqueness_groups, &uniq_constraints)
    })
  }
}

fn resolve_unique_name<'a: 'b, 'b, I>(
  allocator: &'a Allocator,
  uniqueness_groups: &mut UniquenessGroups<'a>,
  constraints: &'b I,
) -> &'a str
where
  &'b I: IntoIterator<Item = &'b UniquenessConstraint<'a>>,
{
  let mut n = constraints
    .into_iter()
    .map(|&c| match c {
      UniquenessConstraint::Constant(_) => 0,
      UniquenessConstraint::Group(group) => {
        let (_, next, reserved) = &mut uniqueness_groups[group];
        if !reserved.is_empty() {
          while reserved.contains(get_mangled_name(*next).as_str()) {
            *next += 1;
          }
        }
        *next
      }
    })
    .max()
    .unwrap_or(0);
  let (n, name) = loop {
    let name = get_mangled_name(n);
    if constraints.into_iter().all(|&c| match c {
      UniquenessConstraint::Constant(s) => s != name.as_str(),
      UniquenessConstraint::Group(group) => !uniqueness_groups[group].2.contains(name.as_str()),
    }) {
      break (n, allocator.alloc_str(&name));
    }
    n += 1;
  };
  for c in constraints {
    if let UniquenessConstraint::Group(group) = c {
      // A different group can force this spelling past some free names.
      // Reserve just that spelling and leave this group's gap available.
      let (_, next, reserved) = &mut uniqueness_groups[*group];
      if *next == n {
        *next += 1;
      } else {
        reserved.insert(name);
      }
    }
  }
  name
}
