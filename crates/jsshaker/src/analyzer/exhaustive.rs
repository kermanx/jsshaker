use std::{
  hash::{Hash, Hasher},
  mem,
  rc::Rc,
};

use oxc::allocator;

use crate::{
  analyzer::{Analyzer, rw_tracking::ReadWriteTarget},
  entity::Entity,
  scope::{CfScopeKind, cf_scope::IncludeState},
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

impl<'a> Analyzer<'a> {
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
    let runner = Rc::new(move |analyzer: &mut Analyzer<'a>| {
      let previous = mem::replace(&mut analyzer.scoping.current_callsite, AstKind2::ENVIRONMENT);
      let ret_val = runner(analyzer);
      analyzer.include(ret_val);
      analyzer.scoping.current_callsite = previous;
      ret_val
    });
    self.exec_exhaustively(kind, true, true, runner)
  }

  pub fn exec_async_or_generator_fn(
    &mut self,
    runner: impl Fn(&mut Analyzer<'a>) -> Entity<'a> + 'a,
  ) -> Entity<'a> {
    self.exec_exhaustively("async/generator", false, true, Rc::new(runner))
  }

  fn exec_exhaustively(
    &mut self,
    _kind: &str,
    drain: bool,
    register: bool,
    runner: Runner<'a>,
  ) -> Entity<'a> {
    #[cfg(feature = "flame")]
    let _kind = &format!("{_kind}@{:06X}", (Rc::as_ptr(&runner) as *const () as usize) & 0xFFFFFF);
    let (result, data) = self.run_to_stability(_kind, drain, register, |analyzer| runner(analyzer));
    if !self.analysis_aborted()
      && let Some(register_deps) = data.register_deps
    {
      self.register_exhaustive_callbacks(drain, runner, register_deps);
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

  fn register_exhaustive_callbacks(
    &mut self,
    drain: bool,
    handler: Runner<'a>,
    deps: allocator::HashSet<ReadWriteTarget<'a>>,
  ) {
    for id in deps {
      self
        .exhaustive_callbacks
        .entry(id)
        .or_default()
        .insert(ExhaustiveCallback { handler: handler.clone(), drain });
    }
  }

  pub fn request_exhaustive_callbacks(&mut self, id: ReadWriteTarget<'a>) -> bool {
    let mut found = false;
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
      // A replay can enqueue more work. Its precision must not depend on
      // which other callbacks happen to be pending in this round.
      self.replay_sites = self.summarize_callbacks.then(Default::default);
      for callback in mem::take(&mut self.pending_deps) {
        self.replay_callback(callback);
        if self.analysis_aborted() {
          break;
        }
      }
    }
    self.replay_sites = None;
    self.callback_base = None;
    !self.analysis_aborted()
  }

  fn replay_callback(&mut self, callback: ExhaustiveCallback<'a>) {
    self.with_callback_scope(|analyzer| {
      let callsite = mem::replace(&mut analyzer.scoping.current_callsite, AstKind2::ENVIRONMENT);
      analyzer.exec_exhaustively("dep", callback.drain, true, callback.handler);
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
