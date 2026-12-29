use crate::module::ModuleId;

use super::Analyzer;

impl Analyzer<'_> {
  pub fn post_analysis(&mut self) {
    self.set_current_module(ModuleId::new(0));

    self.include_exports(ModuleId::new(0));

    let mut round = 0usize;
    loop {
      round += 1;
      if round > 1000 {
        panic!("Possible infinite loop in post analysis");
      }

      // A dynamic import runs after its caller, including when discovered by a callback.
      // Promise resolution can observe namespace exports (including a callable `then`).
      for id in std::mem::take(&mut self.modules.dynamic_imports) {
        self.push_non_det_cf_scope();
        self.exec_module(id);
        self.include_exports(id);
        self.pop_cf_scope();
      }
      let mut dirty = false;
      dirty |= self.call_exhaustive_callbacks();

      if self.config.advanced {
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
