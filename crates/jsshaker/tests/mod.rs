use std::fs;

use insta::{assert_snapshot, glob};
use jsshaker::{JsShakerOptions, TreeShakeConfig, tree_shake, vfs::SingleFileFs};
use oxc::{
  codegen::{CodegenOptions, CommentOptions},
  minifier::MinifierOptions,
};

fn do_tree_shake(input: String) -> String {
  let do_minify = input.contains("@minify");
  let folding = !input.contains("@no-constant-folding");
  let branch_folding = !input.contains("@no-branch-folding");
  let smallest = input.contains("@smallest");
  let safest = input.contains("@safest");
  let advanced = !input.contains("@no-advanced");
  let script = input.contains("@script");
  let shared_globals = input.contains("@shared-globals");
  let react_jsx = input.contains("@react-jsx");
  let mangle_only = input.contains("@mangle-only");
  let result = tree_shake(
    JsShakerOptions {
      vfs: SingleFileFs(input),
      config: {
        let mut config = if safest {
          TreeShakeConfig::safest()
        } else if smallest {
          TreeShakeConfig::smallest()
        } else {
          TreeShakeConfig::recommended()
        };
        if react_jsx {
          config.jsx = jsshaker::TreeShakeJsxPreset::React;
        }
        if mangle_only {
          config.mangling = Some(true);
        }
        config.unknown_global_side_effects = true;
        config.folding = folding;
        config.branch_folding = branch_folding;
        config.advanced = advanced;
        config.script = script;
        config.external_global_writes = shared_globals;
        config
      },
      minify_options: do_minify.then(|| MinifierOptions { mangle: None, ..Default::default() }),
      codegen_options: CodegenOptions { comments: CommentOptions::default(), ..Default::default() },
      source_map: false,
    },
    SingleFileFs::ENTRY_PATH.to_string(),
  );
  result.codegen_return[SingleFileFs::ENTRY_PATH].code.clone()
}

#[test]
fn test() {
  glob!("fixtures/**/*.js", |path| {
    let input = fs::read_to_string(path).unwrap();
    let mut settings = insta::Settings::clone_current();
    settings.set_prepend_module_to_snapshot(false);
    settings.bind(|| {
      assert_snapshot!(do_tree_shake(input));
    })
  });
}
