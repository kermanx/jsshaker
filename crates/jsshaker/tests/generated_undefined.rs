use insta::assert_snapshot;
use jsshaker::{JsShakerOptions, TreeShakeConfig, tree_shake, vfs::SingleFileFs};

#[test]
fn generated_undefined_is_not_shadowed() {
  let result = tree_shake(
    JsShakerOptions {
      vfs: SingleFileFs("function f(undefined) { return void 0 } console.log(f(42));".into()),
      config: TreeShakeConfig::recommended(),
      minify_options: None,
      codegen_options: Default::default(),
      source_map: false,
    },
    SingleFileFs::ENTRY_PATH.into(),
  );
  let code = &result.codegen_return[SingleFileFs::ENTRY_PATH].code;
  assert_snapshot!(code, @r#"function f(undefined) {
	return void 0;
}
console.log(f(42));
"#);
}
