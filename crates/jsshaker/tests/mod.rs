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

#[test]
fn distant_literals() {
  let body = "a".repeat(300);
  let gap = "b".repeat(32768);
  let site = format!(
    r#"keep(function(){{ return /{body}/g }}, /{body}/i, function(){{ return key + "{body}" }});"#
  );
  let source = format!(
    r#"export function send(key, __create) {{ {site} log("{gap}"); {site} keep(/{body}/g); }}"#
  );
  assert_snapshot!(do_tree_shake(source).replace(&gap, "gap").replace(&body, "text"), @r#"
export function send(key, __create) {
	keep(__create_0(0), __create_0(1), function() {
		return key + "text";
	});
	log("gap");
	keep(__create_0(0), __create_0(1), function() {
		return key + "text";
	});
	keep(/text/g);
}
function __create_0(__which) {
	switch (__which) {
		case 0: return function() {
			return /text/g;
		};
		case 1: return /text/i;
	}
}
"#);
}

#[test]
fn adjacent_literals_after_shaking() {
  let pattern = "x".repeat(300);
  let removed = "y".repeat(32768);
  let source = format!(r#"use(/{pattern}/); const dead = "{removed}"; use(/{pattern}/);"#);
  assert_snapshot!(do_tree_shake(source).replace(&pattern, "x"), @"use(/x/);\nuse(/x/);");
}

#[test]
fn wrapped_functions_keep_name_inference() {
  let body = "a".repeat(300);
  let gap = "b".repeat(32768);
  let f = format!(r#"function(){{ return "{body}" }}"#);
  let source =
    format!(r#"obj.m = ({f}); log("{gap}"); let named; named = ({f}); keep(named, (({f})));"#);
  assert_snapshot!(do_tree_shake(source).replace(&gap, "gap").replace(&body, "text"), @r#"
obj.m = __create(0);
log("gap");
let named;
named = function() {
	return "text";
};
keep(named, __create(0));
function __create(__which) {
	switch (__which) {
		case 0: return function() {
			return "text";
		};
	}
}
"#);
}

#[test]
fn distant_strings_and_member_names() {
  let text = "x".repeat(32769);
  let key = "property".repeat(5);
  let source = format!(
    r#"keep($a, obj.{key}(), "{text}");
       keep("{key}", "{text}", {{ "{key}": 1 }});
       require.resolve("{key}"); import("{key}");"#
  );
  assert_snapshot!(do_tree_shake(source).replace(&text, "text").replace(&key, "method"), @r#"
const $a_0 = "method", $b = "text";
keep($a, obj[$a_0](), $b);
keep($a_0, $b, { "method": 1 });
require.resolve("method");
import("method");
"#);
}

#[test]
fn hoisted_export_can_run_before_string_initializers() {
  let text = "x".repeat(32769);
  let source =
    format!(r#"function read() {{ return ["{text}", "{text}"] }} export {{ read as get }}"#);
  assert_snapshot!(do_tree_shake(source).replace(&text, "text"), @r#"
function read() {
	return ["text", "text"];
}
export { read as get };
"#);
}

#[test]
fn function_variants_keep_local_bindings() {
  let gap = "g".repeat(32768);
  let text = "t".repeat(1200);
  let site = |key, n| {
    format!(
      r#"keep(function(__which) {{
    var v = read({n});
    function Store() {{ this.{key} = v }}
    use("{text}");
    report(__which, {n});
    return Store;
  }});"#
    )
  };
  let source = format!(r#"{} show("{gap}"); {}"#, site("a", 1), site("b", 2));
  assert_snapshot!(do_tree_shake(source).replace(&gap, "gap").replace(&text, "body"), @r#"
keep(__create(0));
show("gap");
keep(__create(1));
function __create(__which_0) {
	switch (__which_0) {
		case 0:
		case 1: return function(__which) {
			if (__which_0 === 0) var v = read(1);
			else var v = read(2);
			function Store() {
				if (__which_0 === 0) {
					this.a = v;
				} else {
					this.b = v;
				}
			}
			use("body");
			if (__which_0 === 0) report(__which, 1);
			else report(__which, 2);
			return Store;
		};
	}
}
"#);

  // A conditional block would hide a lexical binding. Hoisting both
  // alternatives would shadow a global read if the declared names differ.
  for (left, right) in [("let x", "let x"), ("var x", "var y")] {
    let source = format!(
      r#"
      keep(function() {{ use("{text}"); {left} = read(1); log(x); log(y) }});
      show("{gap}");
      keep(function() {{ use("{text}"); {right} = read(2); log(x); log(y) }});
    "#
    );
    assert!(!do_tree_shake(source).contains("__create"));
  }
}

#[test]
fn rejected_variants_keep_nested_sharing() {
  let gap = "g".repeat(32768);
  let text = "t".repeat(1200);
  let site = |n| {
    format!(
      r#"keep(function() {{ keep(function() {{ use("{text}") }}); let x = read({n}); log(x); return x; }});"#
    )
  };
  let source = format!(r#"{} show("{gap}"); {}"#, site(1), site(2));
  let output = do_tree_shake(source);
  let uses: Vec<_> = output
    .lines()
    .map(str::trim)
    .filter(|s| s.starts_with("keep(__") || s.starts_with("let x"))
    .collect();
  assert_snapshot!(uses.join("\n"), @"keep(__create(0));
let x = read(1);
keep(__create(0));
let x = read(2);");
}

#[test]
fn grouped_initializers_keep_call_sites() {
  let site = |i: usize| {
    let body = "k".repeat(1040 - i);
    format!(
      r#"var x{i} = (function(v) {{ use("{body}"); log(this); mark(v); return save(v) }})(read({i}));"#
    )
  };
  let gap = "g".repeat(32768);
  let source = format!(
    r#"show(__init); {} {} pause("{gap}"); {} {} use(x0,x1,x2,x3);"#,
    site(0),
    site(1),
    site(2),
    site(3)
  );
  let mut layout = do_tree_shake(source.clone()).replace(&gap, "gap");
  for i in 0..4 {
    layout = layout.replace(&"k".repeat(1040 - i), &i.to_string());
  }
  let compact = layout.replace("\n\t", " ").replace("\n}", " }").replace("}), ", "}),\n");
  assert_snapshot!(compact, @r#"
const __init_0 = (0, function(v) { use("3"); log(void 0); mark(v); return save(v); }),
__init_1 = (0, function(v) { use("2"); log(void 0); mark(v); return save(v); }),
__init_2 = (0, function(v) { use("1"); log(void 0); mark(v); return save(v); }),
__init_3 = (0, function(v) { use("0"); log(void 0); mark(v); return save(v); });
show(__init);
var x0 = __init_3(read(0));
var x1 = __init_2(read(1));
pause("gap");
var x2 = __init_1(read(2));
var x3 = __init_0(read(3));
use(x0, x1, x2, x3);
"#);
  for other in [
    source.replace(&gap, ""),
    format!("// @script\n{source}"),
    format!(r#"eval("use()"); {source}"#),
    format!("function repeat() {{ {source} }} publish(repeat);"),
  ] {
    assert!(!do_tree_shake(other).contains("const __init"));
  }
}
