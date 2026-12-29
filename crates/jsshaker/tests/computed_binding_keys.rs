use jsshaker::{JsShakerOptions, TreeShakeConfig, tree_shake, vfs::SingleFileFs};
use oxc::{allocator::Allocator, parser::Parser, semantic::SemanticBuilder, span::SourceType};

#[test]
fn retained_destructuring_keys_keep_their_bindings() {
  let input = r#"
    function binding(key) {
      const { [key]: value } = {};
      console.log(value);
    }
    binding("missing");

    function inherited(key) {
      const { [key]: value } = {};
      console.log(typeof value);
    }
    inherited("toString");

    function nested(key, { [key]: { value = console.log("default") } = {} } = {}) {}
    nested("missing");

    function assignment(key) {
      let value;
      ({ [key]: value = console.log("assignment") } = {});
    }
    assignment("missing");
  "#;
  let recommended = TreeShakeConfig { advanced: true, ..TreeShakeConfig::recommended() };
  let without_mangling_or_folding = TreeShakeConfig {
    branch_folding: false,
    folding: false,
    mangling: None,
    ..recommended.clone()
  };

  for config in [recommended, without_mangling_or_folding] {
    let result = tree_shake(
      JsShakerOptions {
        vfs: SingleFileFs(input.into()),
        config,
        minify_options: None,
        codegen_options: Default::default(),
        source_map: false,
      },
      SingleFileFs::ENTRY_PATH.to_string(),
    );
    let code = &result.codegen_return[SingleFileFs::ENTRY_PATH].code;
    assert!(code.contains(r#"console.log("default")"#), "{code}");
    assert!(code.contains(r#"console.log("assignment")"#), "{code}");

    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, code, SourceType::mjs()).parse();
    assert!(parsed.errors.is_empty(), "{code}");
    let semantic = SemanticBuilder::new().build(&parsed.program);
    assert!(
      semantic
        .semantic
        .scoping()
        .root_unresolved_references()
        .keys()
        .all(|name| *name == "console"),
      "{code}",
    );
  }
}
