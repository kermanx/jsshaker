use std::{
  cell::Cell,
  hash::{Hash, Hasher},
  mem,
  ops::Range,
  rc::Rc,
};

use oxc::{allocator, span::Span};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
  analyzer::{Analyzer, rw_tracking::ReadWriteTarget},
  dep::CustomDepTrait,
  entity::Entity,
  module::ModuleId,
  scope::{CfScopeId, CfScopeKind, cf_scope::IncludeState},
  utils::CalleeInstanceId,
  utils::ast::AstKind2,
};

#[derive(Debug)]
pub struct ExhaustiveData<'a> {
  pub drain: bool,
  pub register: bool,
  pub clean: bool,
  pub temp_deps: Option<allocator::HashSet<'a, ReadWriteTarget<'a>>>,
  pub register_deps: Option<allocator::HashSet<'a, ReadWriteTarget<'a>>>,
}

type Runner<'a> = Rc<dyn Fn(&mut Analyzer<'a>) -> Entity<'a> + 'a>;

#[derive(Clone)]
pub struct ExhaustiveCallback<'a> {
  // The first execution and every replay share this registration point.
  pub first: usize,
  pub handler: Runner<'a>,
  pub drain: bool,
}
impl PartialEq for ExhaustiveCallback<'_> {
  fn eq(&self, other: &Self) -> bool {
    self.drain == other.drain && Rc::ptr_eq(&self.handler, &other.handler)
  }
}
impl Eq for ExhaustiveCallback<'_> {}
impl Hash for ExhaustiveCallback<'_> {
  fn hash<H: Hasher>(&self, state: &mut H) {
    Rc::as_ptr(&self.handler).hash(state);
  }
}

// A deferred store can expose the value long after the store itself. Its
// inclusion cannot affect a read that preceded that store. Protect just
// that observation, so another alias or a later read can still invalidate.
#[derive(Debug)]
struct FieldWrite<'a> {
  value: Entity<'a>,
  read: usize,
}

impl<'a> CustomDepTrait<'a> for FieldWrite<'a> {
  fn include(&self, analyzer: &mut Analyzer<'a>) {
    let previous = analyzer.replay_reads.published.replace(self.read);
    analyzer.include(self.value);
    analyzer.replay_reads.published = previous;
  }
}

struct LocalRead<'a> {
  callback: ExhaustiveCallback<'a>,
  observed: usize,
  changed: &'a Cell<bool>,
  replay_sites: FxHashMap<(ModuleId, Span), usize>,
}

struct ReplayParent<'a> {
  callees: &'a [CalleeInstanceId],
  parent: Option<&'a Self>,
}

#[derive(Default)]
pub(crate) struct ReplayReads<'a> {
  // Registrations and local observations share a clock. During a replay
  // only observations between registration and replay can become stale.
  next: usize,
  parent: Option<&'a ReplayParent<'a>>,
  published: Option<usize>,
  active: Option<ExhaustiveCallback<'a>>,
  eligible: Range<usize>,
  locals: FxHashMap<ReadWriteTarget<'a>, LocalRead<'a>>,
  widened: FxHashSet<(usize, ModuleId, Span)>,
}

impl<'a> ReplayReads<'a> {
  pub(crate) fn at_recursion_limit(&self, callee: CalleeInstanceId, limit: usize) -> bool {
    std::iter::successors(self.parent, |frame| frame.parent)
      .filter(|frame| frame.callees.contains(&callee))
      .nth(limit.saturating_sub(1))
      .is_some()
  }

  pub(crate) fn subscribe(
    &mut self,
    target: ReadWriteTarget<'a>,
    site: Option<(ModuleId, Span)>,
    allocator: &'a allocator::Allocator,
  ) -> Option<&'a Cell<bool>> {
    let callback = self.active.as_ref()?;
    let read = self.locals.entry(target).or_insert_with(|| LocalRead {
      callback: callback.clone(),
      observed: 0,
      changed: allocator.alloc(Cell::new(false)),
      replay_sites: Default::default(),
    });
    // Only replayed reads can need widening. Keep each affected read site
    // so a single write need not cause another replay for every earlier use.
    if let Some(site) = site.filter(|_| self.eligible.contains(&callback.first)) {
      read.replay_sites.insert(site, self.next);
    }
    read.observed = self.next;
    self.next += 1;
    Some(read.changed)
  }

  fn invalidate(&mut self, id: ReadWriteTarget<'a>) -> Option<ExhaustiveCallback<'a>> {
    let observed = self.locals.get(&id)?.observed;
    if !self.eligible.contains(&observed) || self.published == Some(observed) {
      return None;
    }
    let read = self.locals.remove(&id)?;
    read.changed.set(true);
    for ((module, span), observed) in read.replay_sites {
      if self.eligible.contains(&observed) {
        self.widened.insert((read.callback.first, module, span));
      }
    }
    Some(read.callback)
  }
}

impl<'a> Analyzer<'a> {
  pub(crate) fn defer_field_write(&self, value: Entity<'a>) -> Entity<'a> {
    let Some(obj) = value.as_object() else { return value };
    let reads = &self.replay_reads;
    if !reads.eligible.is_empty() {
      return value;
    }
    let id = ReadWriteTarget::ObjectAll(obj.object_id());
    for key in std::iter::once(id).chain(id.object_write_extra()) {
      if let Some(read) = reads.locals.get(&key)
        && Some(&read.callback) == reads.active.as_ref()
      {
        return self.factory.computed_unknown(FieldWrite { value, read: read.observed });
      }
    }
    value
  }

  pub(crate) fn read_is_dynamic(&self, scope: CfScopeId) -> bool {
    let reads = &self.replay_reads;
    if reads.widened.is_empty() {
      return false;
    }
    let (Some(active), Some(span)) = (&reads.active, self.span_stack.last()) else {
      return false;
    };
    if !reads.widened.contains(&(active.first, self.current_module, *span)) {
      return false;
    }
    // The same helper can read a caller-local object in one context and
    // a captured object in another. Captures have their own subscriptions.
    let depth = self.find_first_different_cf_scope(scope);
    depth > self.callback_cf_base
      && !self
        .scoping
        .cf
        .iter_stack()
        .skip(depth)
        .any(|scope| matches!(&scope.kind, CfScopeKind::Exhaustive(e) if e.register))
  }

  pub(crate) fn request_local_callbacks(&mut self, id: ReadWriteTarget<'a>) -> bool {
    let mut found = false;
    for key in std::iter::once(id).chain(id.object_write_extra()) {
      if let Some(callback) = self.replay_reads.invalidate(key) {
        self.pending_deps.insert(callback);
        found = true;
      }
    }
    found
  }

  pub fn exec_loop(&mut self, runner: impl Fn(&mut Analyzer<'a>)) {
    // A cache hit from a sibling can skip the entry or a later iteration.
    // Distinguish them in a fresh callback and in resumable generators.
    // Synchronous helpers share the caller's budget. Invalidation replays
    // already revisit the body with loop-carried values.
    let owner = self.specialization_base.filter(|&root| {
      self.callback_base.is_none()
        && !self.summarize_callbacks
        && (root + 1 == self.scoping.call.len() || self.call_scope().is_generator)
    });
    let mut first = true;
    let run = |analyzer: &mut Analyzer<'a>| {
      runner(analyzer);
      analyzer.factory.never
    };
    self.run_to_stability("loop", true, false, |analyzer| {
      let Some(root) = owner else { return run(analyzer) };
      let previous =
        mem::replace(&mut analyzer.scoping.call[root].loop_entry, mem::take(&mut first));
      let ret = run(analyzer);
      analyzer.scoping.call[root].loop_entry = previous;
      ret
    });

    let cf_scope = self.cf_scope();
    if cf_scope.include_state != IncludeState::IncludedClean && cf_scope.deps.may_not_included() {
      self.with_analysis_frame(run);
    }
  }

  // A group of values escapes together. Register all of its callable bodies
  // before any one of them can specialize a call to another member.
  pub(crate) fn with_deferred_calls(&mut self, register: impl FnOnce(&mut Self)) {
    if self.deferred_calls.is_some() {
      return register(self);
    }
    self.deferred_calls = Some(vec![]);
    register(self);
    for function in self.deferred_calls.take().unwrap() {
      function.flush_body(self);
    }
  }

  pub fn exec_included_fn(
    &mut self,
    kind: &str,
    runner: impl Fn(&mut Analyzer<'a>) -> Entity<'a> + 'a,
  ) -> Entity<'a> {
    self.register_callback(kind, true, move |analyzer| {
      let previous = mem::replace(&mut analyzer.scoping.current_callsite, AstKind2::ENVIRONMENT);
      let ret_val = runner(analyzer);
      analyzer.include(ret_val);
      analyzer.scoping.current_callsite = previous;
      ret_val
    })
  }

  pub fn exec_async_or_generator_fn(
    &mut self,
    runner: impl Fn(&mut Analyzer<'a>) -> Entity<'a> + 'a,
  ) -> Entity<'a> {
    self.register_callback("async/generator", false, runner)
  }

  fn register_callback(
    &mut self,
    kind: &str,
    drain: bool,
    runner: impl Fn(&mut Analyzer<'a>) -> Entity<'a> + 'a,
  ) -> Entity<'a> {
    // A replay can publish another callback which will re-enter its publisher
    // after the stack has unwound. Only inherit the calls made by this replay,
    // never the stack that happened to drain the queue.
    let first = self.replay_reads.next;
    let mut parent = self.replay_reads.parent;
    if let Some(base) = self.callback_base
      && !self.replay_reads.eligible.is_empty()
    {
      // Synchronous recursion within one replay is already bounded separately.
      let callees = self.scoping.call[base..].iter().map(|scope| scope.callee.instance_id);
      let callees = allocator::Vec::from_iter_in(callees, self.allocator).into_bump_slice();
      parent = Some(self.allocator.alloc(ReplayParent { callees, parent }));
    }
    let handler = Rc::new(move |analyzer: &mut Analyzer<'a>| {
      let previous = analyzer.replay_reads.parent;
      if analyzer.replay_reads.eligible.contains(&first) {
        analyzer.replay_reads.parent = parent;
      }
      let result = runner(analyzer);
      analyzer.replay_reads.parent = previous;
      result
    });
    self.exec_exhaustively(kind, ExhaustiveCallback { first, drain, handler })
  }

  fn exec_exhaustively(&mut self, _kind: &str, callback: ExhaustiveCallback<'a>) -> Entity<'a> {
    #[cfg(feature = "flame")]
    let _kind =
      &format!("{_kind}@{:06X}", (Rc::as_ptr(&callback.handler) as *const () as usize) & 0xFFFFFF);
    self.replay_reads.next += 1;
    let old = self.replay_reads.active.replace(callback.clone());
    let (result, data) =
      self.run_to_stability(_kind, callback.drain, true, |analyzer| (callback.handler)(analyzer));
    self.replay_reads.active = old;
    if !self.analysis_aborted()
      && let Some(deps) = data.register_deps
    {
      for target in deps {
        self.exhaustive_callbacks.entry(target).or_default().insert(callback.clone());
      }
    }
    result
  }

  pub(crate) fn run_to_stability(
    &mut self,
    _kind: &str,
    drain: bool,
    register: bool,
    mut run: impl FnMut(&mut Analyzer<'a>) -> Entity<'a>,
  ) -> (Entity<'a>, Box<ExhaustiveData<'a>>) {
    self.push_cf_scope(
      CfScopeKind::Exhaustive(Box::new(ExhaustiveData {
        drain,
        register,
        clean: true,
        temp_deps: drain.then(|| allocator::HashSet::new_in(self.allocator)),
        register_deps: register.then(|| allocator::HashSet::new_in(self.allocator)),
      })),
      true,
    );
    let mut first_ret = None;
    #[cfg(feature = "flame")]
    let mut round_counter = 0;
    while !self.analysis_aborted() {
      #[cfg(feature = "flame")]
      {
        round_counter += 1;
      }
      self.cf_scope_mut().exited = None;
      #[cfg(feature = "flame")]
      let _scope_guard = flame::start_guard(format!("!{_kind} x{round_counter}"));

      let ret = self.with_analysis_frame(&mut run);
      first_ret.get_or_insert(ret);

      if !self.cf_scope_mut().post_exhaustive_iterate() {
        break;
      }
    }
    let scope = self.pop_cf_scope();
    let CfScopeKind::Exhaustive(data) = scope.kind else {
      unreachable!();
    };
    (first_ret.unwrap_or(self.factory.unknown), data)
  }

  pub fn request_exhaustive_callbacks(&mut self, id: ReadWriteTarget<'a>) -> bool {
    let mut found = self.request_local_callbacks(id);
    let mut do_request = |id: ReadWriteTarget<'a>| {
      if let Some(callbacks) = self.exhaustive_callbacks.get_mut(&id)
        && !callbacks.is_empty()
      {
        self.pending_deps.extend(callbacks.drain());
        found = true;
      }
    };
    do_request(id);
    id.object_write_extra().map(do_request);
    found
  }

  pub(crate) fn resume_tdz_callbacks(&mut self, id: ReadWriteTarget<'a>) {
    if self.callback_base.is_none() {
      self.request_exhaustive_callbacks(id);
    } else if let Some(callbacks) = self.exhaustive_callbacks.remove(&id) {
      // A nested callback can run before the current replay returns. Only
      // resume callbacks blocked on this binding, leaving the queue alone.
      // Keep the current call chain for recursion checks.
      for callback in callbacks {
        if self.analysis_aborted() {
          break;
        }
        self.replay_callback(callback);
      }
    }
  }

  pub fn call_exhaustive_callbacks(&mut self) -> bool {
    // Enqueue invalidations raised by a replay for the next round. Draining
    // recursively would put unrelated handlers on one JavaScript call stack.
    if self.callback_base.is_some() || self.pending_deps.is_empty() || self.analysis_aborted() {
      return false;
    }
    self.callback_base = Some(self.scoping.call.len());
    while !self.pending_deps.is_empty() && !self.analysis_aborted() {
      for callback in mem::take(&mut self.pending_deps) {
        self.replay_callback(callback);
        if self.analysis_aborted() {
          break;
        }
      }
      // The next round can observe writes made during this round.
      self.replay_sites = None;
    }
    self.callback_base = None;
    !self.analysis_aborted()
  }

  fn replay_callback(&mut self, callback: ExhaustiveCallback<'a>) {
    self.with_callback_scope(|analyzer| {
      let callsite = mem::replace(&mut analyzer.scoping.current_callsite, AstKind2::ENVIRONMENT);
      // A previously registered helper can acquire a new write on this run.
      // A callback first published after a read could not have caused it.
      let old = mem::replace(
        &mut analyzer.replay_reads.eligible,
        callback.first..analyzer.replay_reads.next,
      );
      analyzer.exec_exhaustively("dep", callback);
      analyzer.replay_reads.eligible = old;
      analyzer.scoping.current_callsite = callsite;
    });
  }

  // Publishing a callback does not call it on the publisher's stack. Its
  // first analysis and later replays must both stop at their own boundary.
  pub(crate) fn with_callback_scope(&mut self, run: impl FnOnce(&mut Self)) {
    let cf_base = mem::replace(&mut self.callback_cf_base, self.scoping.cf.stack_len());
    let try_catch_depth = self.scoping.try_catch_depth.take();
    run(self);
    self.callback_cf_base = cf_base;
    self.scoping.try_catch_depth = try_catch_depth;
  }

  pub fn has_exhaustive_scope_since(&self, target_depth: usize) -> bool {
    self.scoping.cf.iter_stack().skip(target_depth).any(|scope| scope.kind.is_exhaustive())
  }
}
