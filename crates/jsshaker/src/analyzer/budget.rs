use crate::{Analyzer, entity::Entity};

// The recursion setting controls repeated calls to one function instance. These
// limits also cover fresh closures, mutually recursive functions and callbacks.
pub(crate) const MAX_DEPTH: usize = 256;

pub(crate) struct AnalysisBudget {
  depth: usize,
  remaining: usize,
  arena_limit: usize,
  pub(crate) exhausted: bool,
}

impl Default for AnalysisBudget {
  fn default() -> Self {
    // Keep room for the rest of the process on 32-bit targets.
    let gib = if usize::BITS == 32 { 1 } else { 4 };
    Self { depth: 0, remaining: 250_000, arena_limit: gib << 30, exhausted: false }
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
  pub(crate) fn analysis_step(&mut self) -> bool {
    if self.analysis_aborted() {
      return false;
    }
    if self.budget.remaining == 0 {
      self.budget.exhausted = true;
      self.abort_analysis("Analysis stopped because the total work limit was exceeded");
      return false;
    }
    // The work allowance scales with input size, but a large graph can
    // exhaust memory first. Sampling avoids walking arena chunks every step.
    if self.budget.remaining.is_multiple_of(4096)
      && self.allocator.used_bytes() > self.budget.arena_limit
    {
      self.budget.exhausted = true;
      self.abort_analysis("Analysis stopped because the arena memory limit was exceeded");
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
}

#[cfg(test)]
mod tests {
  use insta::assert_snapshot;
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
  fn exceeding_the_arena_budget_stops_before_entering_the_next_frame() {
    let allocator = Allocator::default();
    let mut analyzer = analyzer(&allocator, "");
    analyzer.budget.remaining = 4097;
    analyzer.budget.arena_limit = allocator.used_bytes();
    analyzer.with_analysis_frame(|analyzer| {
      allocator.alloc([0u8; 64]);
      analyzer.with_analysis_frame(|_| panic!("entered an over-budget call"))
    });
    assert_eq!(analyzer.budget.depth, 0);
    assert_snapshot!(
      analyzer.diagnostics.first().unwrap(),
      @"Analysis stopped because the arena memory limit was exceeded"
    );
  }

  #[test]
  fn recursive_calls_unwind_all_scopes() {
    let allocator = Allocator::default();
    let mut analyzer = analyzer(
      &allocator,
      "function a(n){if(n)return b(n-1)} function b(n){if(n)return a(n-1)} a(300)",
    );
    let module = analyzer.parse_module(SingleFileFs::ENTRY_PATH.into()).unwrap();
    analyzer.exec_module(module);
    analyzer.post_analysis();

    assert!(analyzer.analysis_aborted());
    assert!(analyzer.scoping.call.is_empty());
    assert!(analyzer.scoping.variable.top().is_none());
    assert!(analyzer.span_stack.is_empty());
    assert_snapshot!(
      format!("{}; depth={}, cf_depth={}", analyzer.diagnostics.first().unwrap(),
        analyzer.budget.depth, analyzer.scoping.cf.current_depth()),
      @"Analysis exceeded the maximum call depth of 256; depth=0, cf_depth=0"
    );
  }

  #[test]
  fn callbacks_that_requeue_forever_restore_try_catch_depth() {
    fn requeue<'a>(analyzer: &mut Analyzer<'a>) -> Entity<'a> {
      analyzer.pending_deps.insert(ExhaustiveCallback {
        first: 0,
        handler: Rc::new(requeue),
        drain: true,
      });
      analyzer.factory.never
    }
    let allocator = Allocator::default();
    let mut analyzer = analyzer(&allocator, "");
    analyzer.budget.remaining = 3;
    analyzer.scoping.try_catch_depth = Some(1);
    requeue(&mut analyzer);
    analyzer.call_exhaustive_callbacks();

    assert_snapshot!(
      format!("{}; try_catch={:?}; cf_depth={}", analyzer.diagnostics.first().unwrap(),
        analyzer.scoping.try_catch_depth, analyzer.scoping.cf.current_depth()),
      @"Analysis stopped because the total work limit was exceeded; try_catch=Some(1); cf_depth=0"
    );
    assert!(!analyzer.call_exhaustive_callbacks());
    analyzer.abort_analysis("another failure");
    assert_eq!(analyzer.diagnostics.len(), 1);
  }

  #[test]
  fn exhaustive_loop_stops_even_if_always_dirty() {
    let allocator = Allocator::default();
    let mut analyzer = analyzer(&allocator, "");
    analyzer.budget.remaining = 3;
    let visits = &*allocator.alloc(std::cell::Cell::new(0));
    analyzer.exec_loop(move |analyzer| {
      visits.set(visits.get() + 1);
      analyzer.cf_scope_mut().exhaustive_data_mut().unwrap().clean = false;
    });
    assert_snapshot!(
      format!("{}; visits={}, cf_depth={}", analyzer.diagnostics.first().unwrap(), visits.get(),
        analyzer.scoping.cf.current_depth()),
      @"Analysis stopped because the total work limit was exceeded; visits=3, cf_depth=0"
    );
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
    analyzer.budget.remaining = 8;
    let module = analyzer.parse_module(SingleFileFs::ENTRY_PATH.into()).unwrap();
    analyzer.exec_module(module);
    analyzer.include(Repeat);
    analyzer.post_analysis();
    assert_snapshot!(
      analyzer.diagnostics.first().unwrap(),
      @"Analysis stopped because the total work limit was exceeded"
    );
  }

  #[test]
  fn wide_table_reads_preserve_columns_within_budget() {
    const ROWS: usize = 256;
    let allocator = Allocator::default();
    let mut analyzer = analyzer(&allocator, "");
    let f = analyzer.factory;
    let mut rows = f.vec();
    for i in 0..ROWS {
      let row = analyzer.new_empty_array();
      row.push_element(f.number(7.0));
      row.push_element(if i == 0 { f.undefined } else { f.number(9.0) });
      rows.push(row.into());
    }
    let table = f.union(rows);
    analyzer.budget.arena_limit = allocator.used_bytes() + ROWS * 14 * size_of::<Entity>();
    let columns = ["0", "1"].map(|k| {
      let column = table.get_property(&mut analyzer, (), f.unmangable_string(k));
      let literals = column.get_literals(&analyzer).unwrap();
      let mut labels: Vec<_> =
        literals.into_iter().map(|v| v.to_string(&allocator).as_str()).collect();
      labels.sort_unstable();
      labels.join(" | ")
    });
    // Sample the budget immediately, without needing another 4,096 reads.
    analyzer.budget.remaining = 4096;
    assert!(analyzer.analysis_step());
    assert_snapshot!(columns.join("\n"), @"7\n9 | undefined");
  }
}
