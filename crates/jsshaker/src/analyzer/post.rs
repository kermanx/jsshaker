use crate::module::ModuleId;

use super::Analyzer;

impl Analyzer<'_> {
  pub fn post_analysis(&mut self) {
    if self.analysis_aborted() {
      return;
    }
    self.set_current_module(ModuleId::new(0));

    self.include_exports(ModuleId::new(0));

    let mut round = 0usize;
    while self.next_analysis_round("Post-analysis", &mut round) {
      // A dynamic import runs after its caller, including when discovered by a callback.
      // Promise resolution can observe namespace exports (including a callable `then`).
      // Drain the whole dynamic graph here; a long acyclic import chain is work,
      // not failure to converge. Each module still consumes the shared budget.
      while !self.modules.dynamic_imports.is_empty() && self.analysis_step() {
        for id in std::mem::take(&mut self.modules.dynamic_imports) {
          if !self.analysis_step() {
            break;
          }
          self.push_non_det_cf_scope();
          self.exec_module(id);
          self.include_exports(id);
          self.pop_cf_scope();
        }
      }
      if self.analysis_aborted() {
        break;
      }
      let mut dirty = false;
      dirty |= self.call_exhaustive_callbacks();

      if self.config.advanced && !self.analysis_aborted() {
        dirty |= self.post_analyze_handle_conditional();
        dirty |= self.post_analyze_handle_assoc_deps();
      }
      // dirty |= self.post_analyze_handle_loops();
      if !dirty && self.modules.dynamic_imports.is_empty() {
        break;
      }
    }

    #[cfg(feature = "flame")]
    {
      flamescope::dump(&mut std::fs::File::create("flamescope.json").unwrap()).unwrap();
    }
  }
}
