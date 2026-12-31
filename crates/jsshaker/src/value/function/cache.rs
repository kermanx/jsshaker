use std::cell::{Cell, RefCell};

use oxc::{allocator, semantic::SymbolId};

use crate::{
  Analyzer,
  analyzer::rw_tracking::{ReadWriteTarget, TrackReadCacheable},
  dep::{AssocDepMap, Dep, DepAtom, EntityTrackerDep},
  entity::Entity,
  scope::{VariableScopeId, call_scope::CallScope},
  utils::CalleeInstanceId,
  value::{ArgumentsValue, LiteralValue, TypeofResult, cacheable::Cacheable, call::FnCallInfo},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheScope {
  Shared,
  Callback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FnCachedInput<'a> {
  root: Option<CalleeInstanceId>,
  pub is_ctor: bool,
  pub this: &'a Cacheable<'a>,
  pub args: &'a [Cacheable<'a>],
  pub rest: Option<&'a Cacheable<'a>>,
}

impl FnCachedInput<'_> {
  pub(super) fn scope(&self) -> CacheScope {
    if self.root.is_some() { CacheScope::Callback } else { CacheScope::Shared }
  }
}

// Retain the new source without promoting a shallow use to a full escape.
fn linked_input<'a>(analyzer: &Analyzer<'a>, entity: Entity<'a>) -> Entity<'a> {
  let ty = entity.test_typeof();
  if matches!(ty, TypeofResult::Function | TypeofResult::Object)
    && matches!(
      entity.as_cacheable(analyzer.factory),
      Some(Cacheable::Function(_) | Cacheable::Object(_))
    )
  {
    // Exact identity shares the original value's uses, including any
    // escaping call. A new path to that value needs only its source.
    analyzer.factory.computed_unknown(entity.get_shallow_dep(analyzer.factory))
  } else if ty.intersects(TypeofResult::String) {
    // Equivalent strings already share spelling constraints.
    analyzer.factory.computed_unknown(analyzer.factory.always_mangable_dep(entity))
  } else {
    entity
  }
}

type GuardedReads<'a> = allocator::Vec<'a, (ReadWriteTarget<'a>, &'a Cell<bool>, usize)>;

type FnReads<'a> =
  allocator::HashMap<'a, (VariableScopeId, SymbolId), (Entity<'a>, EntityTrackerDep)>;

#[derive(Debug, Default)]
pub enum FnCacheTrackingData<'a> {
  #[default]
  UnTrackable,
  Tracked {
    reads: FnReads<'a>,
    guards: GuardedReads<'a>,
    call_depth: usize,
    first_function: CalleeInstanceId,
    first_symbol: SymbolId,
  },
}

impl<'a> FnCacheTrackingData<'a> {
  pub fn worst_case() -> Self {
    Self::default()
  }

  pub fn new(analyzer: &Analyzer<'a>, info: &FnCallInfo<'a>) -> Self {
    if info.cache_scope.is_some() {
      Self::Tracked {
        reads: allocator::HashMap::new_in(analyzer.allocator),
        guards: allocator::Vec::new_in(analyzer.allocator),
        call_depth: analyzer.scoping.call.len(),
        first_function: analyzer.factory.next_instance_id(),
        first_symbol: analyzer.symbol_registry.next_symbol_id(),
      }
    } else {
      Self::UnTrackable
    }
  }

  pub fn track_read(
    &mut self,
    assoc_deps: &mut AssocDepMap<'a>,
    target: ReadWriteTarget<'a>,
    cacheable: Option<TrackReadCacheable<'a>>,
    tracker_dep: &mut Option<EntityTrackerDep>,
    calls: &[CallScope<'a>],
  ) {
    let Self::Tracked { reads, guards, call_depth, .. } = self else {
      return;
    };
    match (target, cacheable) {
      (_, Some(TrackReadCacheable::Immutable)) => {}
      (
        ReadWriteTarget::FunctionBody(id),
        Some(TrackReadCacheable::Callee { registered, depth }),
      ) => {
        // A cache hit can stand for several nested activations. Sibling
        // calls share the maximum depth required by any one path.
        let active = calls[*call_depth..].iter().filter(|c| c.callee.instance_id == id).count();
        let required = active + depth;
        if let Some((_, _, previous)) =
          guards.iter_mut().find(|(_, flag, _)| std::ptr::eq(*flag, registered))
        {
          *previous = (*previous).max(required);
        } else {
          guards.push((target, registered, required));
        }
      }
      (target, Some(TrackReadCacheable::InvalidatedBy(changed))) => {
        if !guards.iter().any(|&(_, flag, _)| std::ptr::eq(flag, changed)) {
          guards.push((target, changed, 0));
        }
      }
      (
        ReadWriteTarget::Variable(scope, symbol),
        Some(TrackReadCacheable::Mutable(Some(value))),
      ) => {
        // Every use must carry the tracker, even if earlier reads were discarded.
        let (_, tracker) = reads.entry((scope, symbol)).or_insert_with(|| {
          (value, tracker_dep.unwrap_or_else(|| assoc_deps.alloc_entity_tracker()))
        });
        *tracker_dep = Some(*tracker);
      }
      _ => *self = Self::UnTrackable,
    }
  }
}

#[derive(Debug, Clone, Copy)]
pub struct FnCacheTrackDeps<'a> {
  call_id: DepAtom,
  this: EntityTrackerDep,
  args: &'a [EntityTrackerDep],
  rest: Option<EntityTrackerDep>,
}

impl<'a> FnCacheTrackDeps<'a> {
  pub fn wrap<const UNKNOWN: bool>(
    analyzer: &mut Analyzer<'a>,
    call_id: DepAtom,
    this: &mut Entity<'a>,
    args: &mut ArgumentsValue<'a>,
  ) -> Self {
    let factory = analyzer.factory;
    // A widened body can be reused with a different receiver as well as
    // different positional arguments. Keep each input's dependencies.
    let wrap = |value, dep| {
      if UNKNOWN { factory.computed_unknown((value, dep)) } else { factory.computed(value, dep) }
    };
    let this_dep = analyzer.assoc_deps.alloc_entity_tracker();
    *this = wrap(*this, this_dep);
    let mut arg_deps = allocator::Vec::with_capacity_in(args.elements.len(), factory.allocator);
    let mut new_args = allocator::Vec::with_capacity_in(args.elements.len(), factory.allocator);
    let widen_until = if UNKNOWN { args.elements.len() - args.trailing_undefined() } else { 0 };
    for (index, arg) in args.elements.iter().enumerate() {
      let arg_dep = analyzer.assoc_deps.alloc_entity_tracker();
      arg_deps.push(arg_dep);
      new_args.push(if index >= widen_until || args.is_literal(analyzer, index) {
        factory.computed(*arg, arg_dep)
      } else if let Some(len) = args.literal_array_len(index) {
        // Keep the dependencies of every actual array. No value or alias of
        // the first call may leak into the summary of subsequent calls.
        let array = analyzer.new_empty_array();
        for _ in 0..len {
          array.push_element(factory.unknown);
        }
        factory.computed(array.into(), (*arg, arg_dep))
      } else {
        wrap(*arg, arg_dep)
      });
    }
    args.source = None;
    args.elements = new_args.into_bump_slice();
    let rest_dep = if let Some(rest) = &mut args.rest {
      let rest_dep = analyzer.assoc_deps.alloc_entity_tracker();
      *rest = wrap(*rest, rest_dep);
      Some(rest_dep)
    } else {
      None
    };
    Self { call_id, this: this_dep, args: arg_deps.into_bump_slice(), rest: rest_dep }
  }

  pub(super) fn covers(&self, args: ArgumentsValue<'a>) -> bool {
    self.rest.is_some() || (args.rest.is_none() && args.elements.len() == self.args.len())
  }

  pub fn assoc<const CACHED: bool>(
    self,
    analyzer: &mut Analyzer<'a>,
    call_dep: Dep<'a>,
    this: Entity<'a>,
    args: &ArgumentsValue<'a>,
  ) {
    analyzer.add_assoc_dep(self.call_id, call_dep);
    let mut associate = |tracker, entity| {
      let entity = if CACHED { linked_input(analyzer, entity) } else { entity };
      analyzer.add_assoc_entity_dep(tracker, entity);
    };
    associate(self.this, this);
    // A spread can supply any position after the explicit prefix.
    for (dep, arg) in self.args.iter().zip(args.elements.iter().chain(args.rest.iter().cycle())) {
      associate(*dep, *arg);
    }
    if let Some(dep) = self.rest {
      if let Some(rest) = args.rest {
        associate(dep, rest);
      }
      for arg in args.elements.iter().skip(self.args.len()) {
        associate(dep, *arg);
      }
    }
  }
}

#[derive(Debug)]
pub struct FnCachedInfo<'a> {
  track_deps: FnCacheTrackDeps<'a>,
  reads: FnReads<'a>,
  guards: GuardedReads<'a>,
  has_global_effects: bool,
  ret: Entity<'a>,
}

#[derive(Debug)]
pub struct FnCache<'a> {
  table: RefCell<allocator::HashMap<'a, FnCachedInput<'a>, FnCachedInfo<'a>>>,
}

impl<'a> FnCache<'a> {
  pub fn new_in(alloc: &'a allocator::Allocator) -> Self {
    Self { table: allocator::HashMap::new_in(alloc).into() }
  }

  pub fn get_key<const IS_CTOR: bool>(
    analyzer: &Analyzer<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
    fn_name: &str,
  ) -> Option<FnCachedInput<'a>> {
    if !analyzer.config.enable_fn_cache {
      if let Some(stats) = &analyzer.fn_stats {
        let mut stats = stats.borrow_mut();
        stats.overall.miss_config_disabled += 1;
        stats.get_or_create_fn_stats(fn_name).miss_config_disabled += 1;
      }
      return None;
    }

    let factory = analyzer.factory;
    let Some(this_cacheable) = this.as_cacheable(factory) else {
      if let Some(stats) = &analyzer.fn_stats {
        let mut stats = stats.borrow_mut();
        stats.overall.miss_non_copyable_this += 1;
        stats.get_or_create_fn_stats(fn_name).miss_non_copyable_this += 1;
      }
      return None;
    };
    let this = analyzer.factory.alloc(this_cacheable);

    let mut cargs = analyzer.factory.vec();
    for arg in args.elements {
      if let Some(cacheable) = arg.as_cacheable(factory) {
        cargs.push(cacheable);
      } else {
        if let Some(stats) = &analyzer.fn_stats {
          let mut stats = stats.borrow_mut();
          stats.overall.miss_non_copyable_args += 1;
          stats.get_or_create_fn_stats(fn_name).miss_non_copyable_args += 1;
        }
        return None;
      }
    }

    let rest = if let Some(rest_arg) = args.rest {
      let Some(rest_cacheable) = rest_arg.as_cacheable(factory) else {
        if let Some(stats) = &analyzer.fn_stats {
          let mut stats = stats.borrow_mut();
          stats.overall.miss_rest_params += 1;
          stats.get_or_create_fn_stats(fn_name).miss_rest_params += 1;
        }
        return None;
      };
      Some(analyzer.factory.alloc(rest_cacheable) as &'a Cacheable<'a>)
    } else {
      None
    };

    if let Some(stats) = &analyzer.fn_stats {
      let mut stats = stats.borrow_mut();
      stats.overall.cache_attempts += 1;
      stats.get_or_create_fn_stats(fn_name).cache_attempts += 1;
    }

    // Specialization is charged to the outer callback on a miss. A
    // concrete hit from a different callback would skip its own charge.
    // Fully widened inputs can still share their convergence point.
    let general = matches!(this, Cacheable::Unknown | Cacheable::Literal(LiteralValue::Undefined))
      && cargs.iter().chain(rest).all(|x| matches!(x, Cacheable::Unknown));
    let root = if general || analyzer.summarize_callbacks {
      None
    } else {
      analyzer
        .callback_base
        .max(analyzer.specialization_base)
        .and_then(|base| analyzer.scoping.call.get(base))
        .map(|call| call.callee.instance_id)
    };
    Some(FnCachedInput { root, is_ctor: IS_CTOR, this, args: cargs.into_bump_slice(), rest })
  }

  pub fn retrieve(
    &self,
    analyzer: &mut Analyzer<'a>,
    key: &FnCachedInput<'a>,
    call_dep: Dep<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
    fn_name: &str,
  ) -> Option<Entity<'a>> {
    let table = self.table.borrow();
    let Some((previous, cached)) = table.get_key_value(key) else {
      if let Some(stats) = &analyzer.fn_stats {
        let mut stats = stats.borrow_mut();
        stats.overall.miss_cache_empty += 1;
        stats.get_or_create_fn_stats(fn_name).miss_cache_empty += 1;
      }
      return None;
    };

    // A shallow caller can cache a wrapper that would hit the recursion
    // limit on the current stack. Revisit it with the remaining allowance.
    let start = analyzer.recursion_start().max(analyzer.widening_base);
    let calls = &analyzer.scoping.call[start..];
    let limit = analyzer.config.max_recursion_depth.max(1);
    let valid_guards = cached.guards.iter().all(|&(target, changed, depth)| {
      if changed.get() {
        return false;
      }
      let ReadWriteTarget::FunctionBody(id) = target else { return true };
      calls.len() + depth <= limit
        || calls.iter().filter(|c| c.callee.instance_id == id).count() + depth <= limit
    });
    let compatible = valid_guards
      && cached.reads.iter().all(|(&(scope, symbol), &(last_value, _))| {
        let variable = analyzer.scoping.variable.get(scope).variables[&symbol].borrow();
        variable.exhausted.is_none()
          && variable.value.is_some_and(|now| {
            last_value.exactly_same(now)
              || last_value
                .as_cacheable(analyzer.factory)
                .zip(now.as_cacheable(analyzer.factory))
                .is_some_and(|(before, after)| before.is_compatible(&after))
          })
      });
    if !compatible {
      if let Some(stats) = &analyzer.fn_stats {
        let mut stats = stats.borrow_mut();
        stats.overall.miss_read_dep_incompatible += 1;
        stats.get_or_create_fn_stats(fn_name).miss_read_dep_incompatible += 1;
      }
      return None;
    }

    previous.this.link_strings(analyzer, key.this);
    for (old, new) in previous.args.iter().zip(key.args) {
      old.link_strings(analyzer, new);
    }
    if let (Some(old), Some(new)) = (previous.rest, key.rest) {
      old.link_strings(analyzer, new);
    }

    // Register reads only after validating the entire entry. A hit is still a
    // read for enclosing summaries and loops, even if its value is unchanged.
    for &(target, changed, depth) in &cached.guards {
      let read = match target {
        ReadWriteTarget::FunctionBody(_) => {
          TrackReadCacheable::Callee { registered: changed, depth }
        }
        _ => TrackReadCacheable::InvalidatedBy(changed),
      };
      analyzer.track_read(analyzer.factory.root_cf_scope.unwrap(), target, Some(read));
    }
    let mut replay = Vec::new();
    for (&(scope, symbol), &(last_value, tracker)) in &cached.reads {
      let variable = *analyzer.scoping.variable.get(scope).variables[&symbol].borrow();
      let outer = analyzer.track_read(
        variable.cf_scope,
        ReadWriteTarget::Variable(scope, symbol),
        Some(TrackReadCacheable::Mutable(variable.value)),
      );
      if let Some(value) = variable.value {
        if !last_value.exactly_same(value) {
          let mut value = value;
          if let (Some(old), Some(new)) =
            (last_value.as_cacheable(analyzer.factory), value.as_cacheable(analyzer.factory))
          {
            old.link_strings(analyzer, &new);
            if old == new {
              value = linked_input(analyzer, value);
            }
          }
          replay.push((tracker, analyzer.factory.optional_computed(value, outer)));
        } else if let Some(outer) = outer
          && tracker != outer
        {
          // The original read already carries the value. Re-including it would
          // make a known callee escape just because a caller is being cached.
          replay.push((tracker, analyzer.factory.computed_unknown(outer)));
        }
      }
    }

    if let Some(stats) = &analyzer.fn_stats {
      let mut stats = stats.borrow_mut();
      stats.overall.cache_hits += 1;
      stats.get_or_create_fn_stats(fn_name).cache_hits += 1;
    }

    let track_deps = cached.track_deps;
    let ret = analyzer.factory.computed(cached.ret, call_dep);
    let has_global_effects = cached.has_global_effects;
    drop(table);
    // A live tracker can synchronously execute a function and invalidate the
    // enclosing summary. Register all reads before triggering those effects.
    for (tracker, entity) in replay {
      analyzer.add_assoc_entity_dep(tracker, entity);
    }
    // A summarized call can become necessary after the summary is built.
    // Keep the hit's control dependencies for that deferred inclusion too.
    let assoc_dep = if has_global_effects {
      call_dep
    } else {
      let (exec_deps, _) = analyzer.get_exec_dep(0);
      analyzer.dep((call_dep, exec_deps))
    };
    track_deps.assoc::<true>(analyzer, assoc_dep, this, &args);
    if has_global_effects {
      analyzer.global_effect();
    }

    Some(ret)
  }

  pub fn update(
    &self,
    analyzer: &Analyzer<'a>,
    key: FnCachedInput<'a>,
    ret: Entity<'a>,
    track_deps: FnCacheTrackDeps<'a>,
    tracking_data: FnCacheTrackingData<'a>,
    has_global_effects: bool,
    fn_name: &str,
  ) {
    let FnCacheTrackingData::Tracked { reads, guards, first_function, first_symbol, .. } =
      tracking_data
    else {
      if let Some(stats) = &analyzer.fn_stats {
        let mut stats = stats.borrow_mut();
        stats.overall.miss_state_untrackable += 1;
        stats.get_or_create_fn_stats(fn_name).miss_state_untrackable += 1;
      }
      return;
    };

    if !ret
      .as_cacheable(analyzer.factory)
      .is_some_and(|c| c.is_copyable(first_function, first_symbol))
    {
      if let Some(stats) = &analyzer.fn_stats {
        let mut stats = stats.borrow_mut();
        stats.overall.miss_non_copyable_return += 1;
        stats.get_or_create_fn_stats(fn_name).miss_non_copyable_return += 1;
      }
      return;
    };

    if let Some(stats) = &analyzer.fn_stats {
      let mut stats = stats.borrow_mut();
      stats.overall.cache_updates += 1;
      stats.get_or_create_fn_stats(fn_name).cache_updates += 1;
      stats.cache_table_size = self.table.borrow().len();
    }

    if let Ok(mut table) = self.table.try_borrow_mut() {
      // An equal key can carry different spelling atoms after invalidation.
      table.remove(&key);
      table.insert(key, FnCachedInfo { track_deps, reads, guards, has_global_effects, ret });
    }
  }
}
