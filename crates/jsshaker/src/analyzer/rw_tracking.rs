use oxc::semantic::SymbolId;
use rustc_hash::FxHashSet;

use crate::{
  Analyzer,
  dep::EntityTrackerDep,
  module::ModuleId,
  scope::{CfScopeId, CfScopeKind, VariableScopeId, variable_scope::EntityOrTDZ},
  value::{ObjectId, PropertyKeyValue},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReadWriteTarget<'a> {
  Variable(VariableScopeId, SymbolId),
  DefaultExport(ModuleId),
  FunctionBody(crate::utils::CalleeInstanceId),
  Publication(usize),
  BuiltinProperties(&'static str),
  ObjectAll(ObjectId),
  ObjectField(ObjectId, PropertyKeyValue<'a>),
  __Object(ObjectId),
  Array(ObjectId),
}

#[derive(Debug, Default)]
pub struct BranchAccesses<'a> {
  reads: FxHashSet<ReadWriteTarget<'a>>,
  writes: FxHashSet<ReadWriteTarget<'a>>,
}

impl<'a> BranchAccesses<'a> {
  fn write(&mut self, target: ReadWriteTarget<'a>) {
    self.writes.insert(target);
    self.writes.extend(target.object_write_extra());
  }

  /// Check across alternatives only. A read and write inside one arm
  /// follow JavaScript evaluation order.
  pub fn merge(&mut self, arm: Self) -> bool {
    let conflict = !self.reads.is_disjoint(&arm.writes) || !self.writes.is_disjoint(&arm.reads);
    self.reads.extend(arm.reads);
    self.writes.extend(arm.writes);
    conflict
  }
}

impl<'a> ReadWriteTarget<'a> {
  pub fn object_read_extra(self) -> Option<ReadWriteTarget<'a>> {
    match self {
      ReadWriteTarget::ObjectField(id, _) => Some(ReadWriteTarget::__Object(id)),
      _ => None,
    }
  }

  pub fn object_write_extra(self) -> Option<ReadWriteTarget<'a>> {
    match self {
      ReadWriteTarget::ObjectAll(id) => Some(ReadWriteTarget::__Object(id)),
      ReadWriteTarget::ObjectField(id, _) => Some(ReadWriteTarget::ObjectAll(id)),
      _ => None,
    }
  }
}

#[derive(Debug, Clone, Copy)]
pub enum TrackReadCacheable<'a> {
  Immutable,
  InvalidatedBy(&'a std::cell::Cell<bool>),
  Callee { registered: &'a std::cell::Cell<bool>, depth: usize },
  Mutable(EntityOrTDZ<'a>),
}

impl<'a> Analyzer<'a> {
  pub fn track_read(
    &mut self,
    scope: CfScopeId,
    target: ReadWriteTarget<'a>,
    cacheable: Option<TrackReadCacheable<'a>>,
  ) -> Option<EntityTrackerDep> {
    // A replay has its own readers. The frame draining the queue must
    // still see writes, but it did not perform the replayed reads.
    let target_depth = self.find_first_different_cf_scope(scope).max(self.callback_cf_base);
    let mut nearest_register = None;
    let mut tracker_dep = None;
    // Share the outermost existing tracker with any new inner summaries.
    for scope in self.scoping.cf.iter_stack_mut().skip(target_depth) {
      if let CfScopeKind::Dispatch(accesses) = &mut scope.kind
        && !matches!(cacheable, Some(TrackReadCacheable::Immutable))
      {
        accesses.reads.insert(target);
        accesses.reads.extend(target.object_read_extra());
      }
      // A published function is already using the shared body. Its caller
      // no longer depends on the earlier specialization.
      if matches!(cacheable, Some(TrackReadCacheable::Callee { registered, .. }) if registered.get())
      {
        continue;
      }
      if let Some(data) = scope.fn_cache_tracking_data_mut() {
        data.track_read(
          &mut self.assoc_deps,
          target,
          cacheable,
          &mut tracker_dep,
          &self.scoping.call,
        );
      }
      if let Some(data) = scope.exhaustive_data_mut() {
        if data.clean
          && let Some(temp_deps) = data.temp_deps.as_mut()
        {
          temp_deps.insert(target);
          target.object_read_extra().map(|id| temp_deps.insert(id));
        }
        if let Some(register_deps) = data.register_deps.as_mut() {
          nearest_register = Some(register_deps);
        }
      }
    }
    // A replayed helper may write to a caller's local after it was read.
    // Only subscribe to future writes. The current execution still follows
    // source order, so these locals must not enter temp_deps.
    if nearest_register.is_none()
      && match target {
        ReadWriteTarget::Array(_)
        | ReadWriteTarget::ObjectAll(_)
        | ReadWriteTarget::ObjectField(..) => true,
        // TDZ readers already resume on initialization.
        ReadWriteTarget::Variable(..) => {
          matches!(cacheable, Some(TrackReadCacheable::Mutable(Some(_))))
        }
        _ => false,
      }
    {
      let site = self.span_stack.last().map(|span| (self.current_module, *span));
      for key in std::iter::once(target).chain(target.object_read_extra()) {
        let Some(changed) = self.replay_reads.subscribe(key, site, self.allocator) else { break };
        for scope in self.scoping.cf.iter_stack_mut().skip(self.callback_cf_base).rev() {
          if scope.exhaustive_data_mut().is_some_and(|data| data.register) {
            break;
          }
          if let Some(data) = scope.fn_cache_tracking_data_mut() {
            data.track_read(
              &mut self.assoc_deps,
              key,
              Some(TrackReadCacheable::InvalidatedBy(changed)),
              &mut tracker_dep,
              &self.scoping.call,
            );
          }
        }
      }
    } else if let Some(register_deps) = nearest_register {
      register_deps.insert(target);
      target.object_read_extra().map(|id| register_deps.insert(id));
    }
    tracker_dep
  }

  // Escaping an object only invalidates its shape once, but each dispatch
  // arm exposing it can independently affect a sibling's earlier read.
  pub(crate) fn track_escaped_write(&mut self, target: ReadWriteTarget<'a>) {
    self.request_local_callbacks(target);
    for scope in self.scoping.cf.iter_stack_mut() {
      if let CfScopeKind::Dispatch(accesses) = &mut scope.kind {
        accesses.write(target);
      }
    }
  }

  /// Invalidate summaries without asking an already exhausted loop to run again.
  /// Returns whether an enclosing callback can run again.
  pub fn invalidate_fn_cache_since(&mut self, depth: usize) -> bool {
    let mut register = false;
    for scope in self.scoping.cf.iter_stack_mut().skip(depth) {
      if let Some(data) = scope.fn_cache_tracking_data_mut() {
        *data = Default::default();
      }
      if let Some(data) = scope.exhaustive_data_mut() {
        register |= data.register;
      }
    }
    register
  }

  /// Returns `Some` for exhaustive write tracking, `Some(true)` if exhausted_forever
  pub fn track_write(&mut self, scope_depth: usize, target: ReadWriteTarget<'a>) -> Option<bool> {
    let mut exhaustive_drain = false;
    let mut exhaustive_register = false;
    let mut must_mark = true;
    let active_body = match target {
      ReadWriteTarget::FunctionBody(id) => {
        self.scoping.call.iter().any(|frame| frame.callee.instance_id == id)
      }
      _ => false,
    };
    for depth in scope_depth..self.scoping.cf.stack_len() {
      let scope = self.scoping.cf.data_at_mut(depth);
      if let CfScopeKind::Dispatch(accesses) = &mut scope.kind {
        accesses.write(target);
      }
      // A recursive cutoff can replace the very call an active callback
      // just specialized. It has not yet subscribed to future invalidations.
      // Completed callbacks are notified when the shared body is installed.
      if matches!(target, ReadWriteTarget::FunctionBody(_)) {
        if active_body
          && let Some(data) = scope.exhaustive_data_mut()
          && data.register
          && data.temp_deps.as_ref().is_some_and(|deps| deps.contains(&target))
        {
          data.clean = false;
        }
        continue;
      }
      // A replayable write would have to preserve both order and control
      // dependencies. A conditional write can leave an earlier write visible.
      if let Some(data) = scope.fn_cache_tracking_data_mut() {
        *data = Default::default();
      }
      if let Some(data) = scope.exhaustive_data_mut() {
        exhaustive_drain |= data.drain;
        exhaustive_register |= data.register;
        if (must_mark || data.register_deps.is_some())
          && data.clean
          && let Some(temp_deps) = &data.temp_deps
        {
          if temp_deps.contains(&target)
            || target.object_write_extra().is_some_and(|t| temp_deps.contains(&t))
          {
            data.clean = false;
          }
          must_mark = false;
        }
      }
    }
    exhaustive_drain.then_some(exhaustive_register)
  }
}
