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
