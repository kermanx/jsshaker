use std::cell::RefCell;

use oxc::allocator;

use super::{CustomDepTrait, DepTrait};
use crate::{
  analyzer::{Analyzer, rw_tracking::ReadWriteTarget},
  entity::Entity,
  value::TypeofResult,
};

#[derive(Debug, Clone, Copy)]
pub struct LazyDep<'a, T: DepTrait<'a> + 'a>(pub &'a RefCell<Option<allocator::Vec<'a, T>>>);

impl<'a, T: DepTrait<'a> + 'a> CustomDepTrait<'a> for LazyDep<'a, T> {
  fn include(&self, analyzer: &mut Analyzer<'a>) {
    if let Some(deps) = self.0.take() {
      analyzer.request_exhaustive_callbacks(self.publication());
      analyzer.include(deps);
    }
  }
}

impl<'a, T: DepTrait<'a> + 'a> LazyDep<'a, T> {
  fn publication(&self) -> ReadWriteTarget<'a> {
    // Each arena cell lives for the whole analysis. All its pending writes
    // become observable together when the cell is drained for the first time.
    ReadWriteTarget::Publication(self.0.as_ptr().addr())
  }

  // An escaped callback can store a closure and then call out. Another
  // entry point may invoke that closure before the writer returns. Replay
  // the writer if the value escapes later, including through an object.
  pub(crate) fn track_writer(&self, analyzer: &mut Analyzer<'a>, depth: usize, value: Entity<'a>) {
    let depth = depth.max(analyzer.callback_cf_base);
    if self.is_included()
      || !value.test_typeof().intersects(TypeofResult::Object | TypeofResult::Function)
    {
      return;
    }
    let Some(register) = analyzer
      .scoping
      .cf
      .iter_stack_mut()
      .skip(depth)
      .rev()
      .find_map(|s| s.exhaustive_data_mut()?.register_deps.as_mut())
    else {
      return;
    };
    register.insert(self.publication());
    // A cached wrapper would skip the write on replay.
    analyzer.invalidate_fn_cache_since(depth);
  }

  pub fn push(&self, analyzer: &mut Analyzer<'a>, dep: T) {
    let mut deps_ref = self.0.borrow_mut();
    if let Some(deps) = deps_ref.as_mut() {
      deps.push(dep);
    } else {
      drop(deps_ref);
      analyzer.include(dep);
    }
  }

  pub fn push_defer(&self, dep: T, deferred_deps: &mut Vec<T>) {
    let mut deps_ref = self.0.borrow_mut();
    if let Some(deps) = deps_ref.as_mut() {
      deps.push(dep);
    } else {
      drop(deps_ref);
      deferred_deps.push(dep);
    }
  }

  pub fn is_included(&self) -> bool {
    self.0.borrow().is_none()
  }
}
