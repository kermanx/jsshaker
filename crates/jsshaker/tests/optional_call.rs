use insta::assert_snapshot;
use jsshaker::{JsShakerOptions, TreeShakeConfig, tree_shake, vfs::SingleFileFs};

#[test]
fn dropped_optional_chain_without_effects() {
  let mut config = TreeShakeConfig::recommended();
  config.advanced = true;
  config.branch_folding = false;

  let result = tree_shake(
    JsShakerOptions {
      vfs: SingleFileFs(
        "let fn, obj, key; fn?.(); obj?.[key]; obj?.[key].x; obj.method?.().x;".to_owned(),
      ),
      config,
      minify_options: None,
      codegen_options: Default::default(),
      source_map: false,
    },
    SingleFileFs::ENTRY_PATH.to_owned(),
  );

  assert_snapshot!(result.codegen_return[SingleFileFs::ENTRY_PATH].code, @r#"
    __non_nullish__(fn);
    __non_nullish__(obj);
    __non_nullish__(obj);
    __non_nullish__(obj._);
    var __non_nullish__ = (v) => v !== null && v !== undefined;
    "#);
}
