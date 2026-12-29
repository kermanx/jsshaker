use crate::{Analyzer, entity::Entity};

// The recursion setting controls repeated calls to one function instance. These
// limits also cover fresh closures, mutually recursive functions and callbacks.
const MAX_DEPTH: usize = 128;
const MAX_ROUNDS: usize = 1_000;

pub(crate) struct AnalysisBudget {
  aborted: bool,
  depth: usize,
  remaining: usize,
}

impl Default for AnalysisBudget {
  fn default() -> Self {
    Self { aborted: false, depth: 0, remaining: 250_000 }
  }
}

impl AnalysisBudget {
  pub(crate) fn add_source(&mut self, bytes: usize) {
    // Allow small programs to do substantial work, then scale with the total
    // size of the module graph. Each source file contributes only once.
    self.remaining = self.remaining.saturating_add(bytes.saturating_mul(32));
  }
}

impl<'a> Analyzer<'a> {
  pub(crate) fn abort_analysis(&mut self, message: impl Into<String>) {
    if !self.budget.aborted {
      self.budget.aborted = true;
      self.diagnostics.insert(message.into());
    }
  }

  pub(crate) fn analysis_aborted(&self) -> bool {
    self.budget.aborted
  }

  pub(crate) fn analysis_step(&mut self) -> bool {
    if self.analysis_aborted() {
      return false;
    }
    if self.budget.remaining == 0 {
      self.abort_analysis("Analysis stopped because the total work limit was exceeded");
      return false;
    }
    self.budget.remaining -= 1;
    true
  }

  pub(crate) fn with_analysis_frame(
    &mut self,
    run: impl FnOnce(&mut Self) -> Entity<'a>,
  ) -> Entity<'a> {
    if !self.analysis_step() {
      return self.factory.unknown;
    }
    if self.budget.depth >= MAX_DEPTH {
      self.abort_analysis(format!("Analysis exceeded the maximum call depth of {MAX_DEPTH}"));
      return self.factory.unknown;
    }

    self.budget.depth += 1;
    let result = run(self);
    self.budget.depth -= 1;
    result
  }

  pub(super) fn next_analysis_round(&mut self, phase: &str, rounds: &mut usize) -> bool {
    if self.analysis_aborted() {
      return false;
    }
    if *rounds >= MAX_ROUNDS {
      self.abort_analysis(format!("{phase} did not converge after {MAX_ROUNDS} rounds"));
      return false;
    }
    *rounds += 1;
    true
  }
}

#[cfg(test)]
mod tests {
  use std::rc::Rc;

  use oxc::allocator::Allocator;

  use crate::{
    Analyzer, TreeShakeConfig,
    analyzer::exhaustive::ExhaustiveCallback,
    dep::{CustomDepTrait, DepAtom},
    entity::Entity,
    vfs::SingleFileFs,
  };

  fn analyzer<'a>(allocator: &'a Allocator, source: &str) -> Analyzer<'a> {
    let config = allocator.alloc(TreeShakeConfig {
      advanced: true,
      max_recursion_depth: usize::MAX,
      ..TreeShakeConfig::recommended()
    });
    Analyzer::new_in(Box::new(SingleFileFs(source.into())), config, allocator)
  }

  #[test]
  fn recursive_calls_unwind_all_scopes() {
    for source in [
      "function a(){return b()} function b(){return a()} a()",
      "const apply = (() => {}).apply, args = [apply, null]; args[1] = args; apply.apply(apply, args)",
    ] {
      let allocator = Allocator::default();
      let mut analyzer = analyzer(&allocator, source);
      let module = analyzer.parse_module(SingleFileFs::ENTRY_PATH.into());
      analyzer.exec_module(module);
      analyzer.post_analysis();

      assert!(analyzer.analysis_aborted());
      assert!(analyzer.diagnostics.first().unwrap().contains("maximum call depth"));
      assert_eq!(analyzer.budget.depth, 0);
      assert!(analyzer.scoping.call.is_empty());
      assert!(analyzer.scoping.variable.top().is_none());
      assert_eq!(analyzer.scoping.cf.current_depth(), 0);
      assert!(analyzer.span_stack.is_empty());
    }
  }

  #[test]
  fn callbacks_that_requeue_forever_restore_try_catch_depth() {
    fn requeue<'a>(analyzer: &mut Analyzer<'a>) -> Entity<'a> {
      analyzer.pending_deps.insert(ExhaustiveCallback { handler: Rc::new(requeue), drain: true });
      analyzer.factory.never
    }
    let allocator = Allocator::default();
    let mut analyzer = analyzer(&allocator, "");
    analyzer.scoping.try_catch_depth = Some(1);
    requeue(&mut analyzer);
    analyzer.call_exhaustive_callbacks();

    assert!(analyzer.diagnostics.first().unwrap().contains("Callback analysis did not converge"));
    assert_eq!(analyzer.scoping.try_catch_depth, Some(1));
    assert_eq!(analyzer.scoping.cf.current_depth(), 0);
    assert!(!analyzer.call_exhaustive_callbacks());
  }

  #[test]
  fn exhaustive_loop_stops_even_if_always_dirty() {
    let allocator = Allocator::default();
    let mut analyzer = analyzer(&allocator, "");
    analyzer.exec_loop(|analyzer| {
      analyzer.cf_scope_mut().exhaustive_data_mut().unwrap().clean = false;
    });
    assert!(analyzer.diagnostics.first().unwrap().contains("Exhaustive analysis did not converge"));
    assert_eq!(analyzer.scoping.cf.current_depth(), 0);
  }

  #[test]
  fn post_analysis_stops_even_if_dependencies_are_recreated() {
    #[derive(Debug)]
    struct Repeat;

    impl<'a> CustomDepTrait<'a> for Repeat {
      fn include(&self, analyzer: &mut Analyzer<'a>) {
        analyzer.add_assoc_dep(DepAtom::placeholder(), analyzer.dep(Repeat));
      }
    }

    let allocator = Allocator::default();
    let mut analyzer = analyzer(&allocator, "");
    let module = analyzer.parse_module(SingleFileFs::ENTRY_PATH.into());
    analyzer.exec_module(module);
    analyzer.include(Repeat);
    analyzer.post_analysis();
    assert!(analyzer.diagnostics.first().unwrap().contains("Post-analysis did not converge"));
  }

  #[test]
  fn total_work_limit_is_shared_and_keeps_the_first_failure() {
    let allocator = Allocator::default();
    let mut analyzer = analyzer(&allocator, "");
    analyzer.budget.remaining = 1;
    assert!(analyzer.analysis_step());
    analyzer.exec_loop(|_| panic!("out of budget"));
    analyzer.abort_analysis("another failure");
    assert_eq!(analyzer.diagnostics.len(), 1);
    assert!(analyzer.diagnostics.first().unwrap().contains("total work limit"));
  }
}
