use std::collections::HashMap;

use insta::assert_snapshot;
use jsshaker::{JsShakerOptions, TreeShakeConfig, tree_shake, vfs::MultiModuleFs};
use oxc::{codegen::CodegenOptions, minifier::MinifierOptions};

fn shake(vfs: MultiModuleFs) -> jsshaker::JsShakerReturn {
  tree_shake(
    JsShakerOptions {
      vfs,
      config: TreeShakeConfig::recommended(),
      minify_options: None::<MinifierOptions>,
      codegen_options: CodegenOptions::default(),
      source_map: false,
    },
    "entry.js".into(),
  )
}

#[test]
fn dynamic_import_chain_over_a_thousand_modules_is_valid() {
  const MODULES: usize = 1_005;
  let mut files = HashMap::with_capacity(MODULES + 1);
  files.insert("entry.js".into(), "import('./m0000.js')".into());
  for index in 0..MODULES {
    let source = if index + 1 == MODULES {
      "export const done = true".to_owned()
    } else {
      format!("import('./m{:04}.js')", index + 1)
    };
    files.insert(format!("m{index:04}.js"), source);
  }

  let result = shake(MultiModuleFs::new(files).unwrap());
  assert_snapshot!(
    format!("modules={}, diagnostics={}", result.codegen_return.len(), result.diagnostics.len()),
    @"modules=1006, diagnostics=0"
  );
}

#[test]
fn runaway_recursive_calls_stop_with_a_diagnostic() {
  use jsshaker::vfs::SingleFileFs;

  let source = "function recurse(value) { return recurse([value, value]); } recurse(0)";
  let result = tree_shake(
    JsShakerOptions {
      vfs: SingleFileFs(source.into()),
      config: TreeShakeConfig { max_recursion_depth: usize::MAX, ..TreeShakeConfig::recommended() },
      minify_options: None,
      codegen_options: CodegenOptions::default(),
      source_map: false,
    },
    SingleFileFs::ENTRY_PATH.into(),
  );
  assert_snapshot!(
    format!("modules={}, diagnostic={:?}", result.codegen_return.len(), result.diagnostics.first()),
    @"modules=0, diagnostic=Some(\"Analysis exceeded the maximum call depth of 128\")"
  );
}
