use crate::module::ModuleId;

use super::Analyzer;

impl Analyzer<'_> {
  pub fn post_analysis(&mut self) {
    if self.analysis_aborted() {
      return;
    }
    self.set_current_module(ModuleId::new(0));

    self.include_exports(ModuleId::new(0));

    let mut grouped = false;
    while self.analysis_step() {
      // Each module enters the queue at most once. Drain newly discovered
      // targets in request order without charging graph depth as replay rounds.
      if !grouped && !self.modules.dynamic_imports.is_empty() {
        self.modules.group_lazy_dependencies();
        grouped = true;
      }
      while let Some(id) = self.modules.dynamic_imports.pop_front() {
        if !self.analysis_step() {
          return;
        }
        self.push_non_det_cf_scope();
        self.exec_module(id);
        self.include_exports(id);
        self.pop_cf_scope();
      }
      let mut dirty = false;
      dirty |= self.call_exhaustive_callbacks();

      if self.config.advanced && !self.analysis_aborted() {
        dirty |= self.post_analyze_handle_conditional();
        dirty |= self.post_analyze_handle_assoc_deps();
      }
      if !dirty && self.modules.dynamic_imports.is_empty() && !self.limit_long_string_folding() {
        break;
      }
    }

    #[cfg(feature = "flame")]
    {
      flamescope::dump(&mut std::fs::File::create("flamescope.json").unwrap()).unwrap();
    }
  }
}
