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
fn string_pool_prioritizes_frequent_members_when_short_names_run_out() {
  let gap = "g".repeat(32769);
  let pad = "x".repeat(32);
  let output = |count| {
    let items = (0..count).map(|i| format!(r#""item{i}{pad}","#)).collect::<String>();
    let source = format!(
      r#"keep($a, $_, obj.hot{pad}(), obj.cold{pad}());
         keep({items}"{gap}");
         keep({items}"{gap}", "hot{pad}", obj.hot{pad}, "cold{pad}");"#
    );
    let code = do_tree_shake(source).replace(&pad, "").replace(&gap, "gap");
    let mut lines = code.lines();
    let keys: Vec<_> = lines.next().unwrap().split(", ").filter(|s| !s.contains("item")).collect();
    format!("{}\n{}", keys.join(", "), lines.next().unwrap())
  };
  // Include the hot and cold keys and the gap itself in the pool size.
  assert_snapshot!(output(51), @r#"
const $a_0 = "hot", $b = "cold", $__0 = "gap";
keep($a, $_, obj[$a_0](), obj[$b]());
"#);
  assert_snapshot!(output(52), @r#"
const $a_0 = "cold", $$ = "gap", $__0 = "hot"
keep($a, $_, obj[$__0](), obj[$a_0]());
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
fn pool_excludes_early_default_arguments_and_helpers() {
  let text = "x".repeat(32769);
  let input = format!(
    r#"function leaf() {{ return "{text}" }}
       function bridge(a = leaf()) {{ return () => a }}
       export {{ bridge as entry }};
       function late() {{ return ["{text}", "{text}"] }}
       keep(late);"#
  );
  assert_snapshot!(do_tree_shake(input).replace(&text, "text"), @r#"
const $a = "text";
function leaf() {
	return "text";
}
function bridge(a = leaf()) {
	return () => a;
}
export { bridge as entry };
function late() {
	return [$a, $a];
}
keep(late);
"#);
}

#[test]
fn default_export_can_return_an_early_closure() {
  let text = "x".repeat(32769);
  let input = format!(
    r#"function early() {{ return "{text}" }}
       export default function() {{ return () => early() }}
       publish("{text}", "{text}");"#
  );
  assert_snapshot!(do_tree_shake(input).replace(&text, "text"), @r#"
const $a = "text";
function early() {
	return "text";
}
export default function() {
	return () => early();
}
publish($a, $a);
"#);
}

#[test]
fn smaller_pools_need_distributed_reuse() {
  let gap = "g".repeat(32768);
  let output = |length: usize, rows, extra: &str| {
    let pad = "x".repeat(length - 2);
    let keys = (0..16).map(|i| format!(r#""{pad}{i:02}","#)).collect::<String>();
    let input =
      (0..rows).map(|i| format!(r#"keep({keys}); {extra} gap("{gap}{i}");"#)).collect::<String>();
    let code = do_tree_shake(input);
    let calls: Vec<_> = code.lines().filter(|line| line.starts_with("keep(")).collect();
    assert_eq!(calls.len(), rows);
    assert!(calls.iter().all(|s| *s == calls[0]));
    calls[0].replace(&pad, "")
  };
  let fields = (0..16).map(|i| format!("commonPropertyName_{i:02}:0,")).collect::<String>();
  let objects = format!("useKeys({{{fields}}}, {{{fields}}});");
  let unpooled = output(256, 3, &objects);
  assert_eq!(unpooled, output(16, 16, ""));
  assert_snapshot!(unpooled, @r#"keep("00", "01", "02", "03", "04", "05", "06", "07", "08", "09", "10", "11", "12", "13", "14", "15");"#);
  assert_snapshot!(output(16, 17, ""), @"keep($a, $b, $c, $d, $e, $f, $g, $h, $i, $j, $k, $l, $m, $n, $o, $p);");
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

#[test]
fn numeric_table_columns_keep_keys_and_row_order() {
  let rows = (0..255).map(|i| format!(r#""{}":[1,-2],"#, 3 * i)).collect::<String>()
    + r#""4294967295":[1,-2]"#;
  let gap = " ".repeat(32768);
  let source = format!("{gap}show(__rows2); const dict={{data:{{{rows}}}}}; keep(dict);");
  let deltas = format!("\t0,\n{}\t4294966533,\n", "\t3,\n".repeat(254));
  let columns = format!("{deltas}{}{}\t-2", "\t1,\n".repeat(256), "\t-2,\n".repeat(255));
  let compact = do_tree_shake(source.clone()).replace(&columns, "\tcolumns");
  assert_snapshot!(compact, @r#"
show(__rows2);
const dict = { data: __rows2_0([
	columns
]) };
keep(dict);
function __rows2_0(a) {
	let t = { __proto__: null }, k = 0;
	for (let i = 0, n = a.length / 3; i < n; i++) t[k += a[i]] = [a[i + 1 * n], a[i + 2 * n]];
	return { ...t };
}
"#);

  assert!(!do_tree_shake(source.replace("4294967295", "4294967296")).contains("function __rows"));
  for key in [r#""00""#, "3", "4", "[key()]"] {
    assert!(!do_tree_shake(source.replace(r#""0""#, key)).contains("function __rows"));
  }
  for first in ["0:[,1]", "0:[1,-2,3]", "0:[log(1),-2]", "...other"] {
    let input = source.replace(r#""0":[1,-2]"#, first);
    assert!(!do_tree_shake(input).contains("function __rows"));
  }
  // Whole rows that change together would lose their correlation.
  let noisy = (0..256).map(|i| format!("{i}:[{i},{i},{i}],")).collect::<String>();
  assert!(!do_tree_shake(source.replace(&rows, &noisy)).contains("function __rows"));
}

#[test]
fn shared_integer_tables_match_runs_and_leave_exceptions() {
  let gap = " ".repeat(32768);
  let ints = (0..66).map(|i| format!("k{i}:{},", i * 257)).collect::<String>();
  let bytes = (0..66).map(|i| format!("k{i}:[{i},{i}],")).collect::<String>();
  let hex = (0..66).map(|i| format!("k{i}:'u{:04x}',", i * 257)).collect::<String>();
  let source = format!(
    "{gap}show(__words,__wordRange);const a={{{ints}}},b={{data:{{{bytes}}}}},c={{{hex}}};keep(a,b,c);"
  ).replace("k32:[", "extra:read(),k32:[");
  let output = do_tree_shake(source.clone());
  assert!(output.contains("const __words_0 = ["));
  let calls = output
    .split("...__wordRange_0(")
    .skip(1)
    .map(|s| s.split_once(')').unwrap().0)
    .collect::<Vec<_>>();
  assert_snapshot!(calls.join("\n"), @r#"
    0, 132, 0
    0, 64, 2
    64, 132, 2
    0, 132, 4, "u"
    "#);
  assert!(output.contains("extra: read()"));
  for bad in ["[-0,0]", "[,0]", "[0,256]", "[read(),0]", "[1,0]"] {
    assert!(!do_tree_shake(source.replace("[0,0]", bad)).contains("function __wordRange"));
  }
  for other in [
    source.replace("k0:0,", "k0:4294967296,"),
    source.replace("k0:0,", "k0:-0,"),
    source.replace("k0:0,", "__proto__:0,"),
    source.replace("k0:0,", "[key()]:0,"),
    source.replace("k0:0,", "k1:0,"),
    source.replace("u0000", "U0000"),
    source.replace(&hex, &ints),
    source.replace("k16:[", "split:read(),k16:["),
    source.replace(&gap, ""),
    format!("eval(code);{source}"),
    format!("// @script\n{source}"),
    format!("// @no-advanced\n{source}"),
  ] {
    assert!(!do_tree_shake(other).contains("function __wordRange"));
  }
}

#[test]
fn sparse_rows_preserve_call_shapes_and_references() {
  let gap = " ".repeat(32768);
  let rows = (0..256).map(|i| format!("{{3:A,4:[{i},2]}},op(A,[1,{i}]),")).collect::<String>();
  let source = format!(
    "{gap}show(__rowData,__readRows); const out=(function(){{var op=host,A=[2,3];\
     var rec={{rows:[{rows}op([3],A,{{}}),op(A,42,{{2147483647:536870911}})]}};\
     return rec}})(); keep(out);"
  );
  let code = do_tree_shake(source.clone());
  assert!(code.contains("const __rowData_0 = [["));
  assert!(code.contains("function __readRows_0("));
  assert!(code.contains(&format!("\"{}\"", "de".repeat(256) + "______b")));
  assert!(code.contains(&format!("\"{}\"", "bl".repeat(256) + "8_____b")));
  // Bare two-field object, two arguments, then empty and nonempty third arguments.
  let call = code.split_once("rows: ").unwrap().1.split_once(" };").unwrap().0;
  let call = call.split_whitespace().collect::<String>().replace(&"4,1,".repeat(256), "4,1,...,");
  assert_snapshot!(call, @"__readRows_0(op,[A],[4,1,...,3,5],[[3]],__rowData_0[0])");
  for replacement in [
    "op(A,42,{2147483648:0})",
    "op(A,42,{1:536870912})",
    "op(A,42,{[key()]:1})",
    "op(A,42,{'01':2})",
    "op(A,42,{4:-0})",
    "op(A,42,{4:read()})",
    "op(A,42,{4:[,]})",
    "op?.(A,42)",
    "other(A,42)",
    "op(...args)",
    "op(A,42,{},0)",
  ] {
    let input = source.replace("op(A,42,{2147483647:536870911})", replacement);
    assert!(!do_tree_shake(input).contains("function __readRows"), "{replacement}");
  }
  for input in [
    source.replace("var rec=", "expose(()=>A=[]);var rec="),
    source.replace("var rec=", "expose(()=>({op}=update()));var rec="),
    source.replace("var rec=", "expose(()=>{for(op of xs){}});var rec="),
    source.replace("var rec=", "eval(code);var rec="),
    source.replace(&rows, &"op(A,[1,2]),".repeat(1024)),
    source.replace(&gap, ""),
    format!("// @script\n{source}"),
    format!("// @no-advanced\n{source}"),
  ] {
    assert!(!do_tree_shake(input).contains("function __readRows"));
  }
}

#[test]
fn dense_index_with_partial_inverse() {
  let keys = (0..128).map(|i| format!("\t\"k{i}\"")).collect::<Vec<_>>().join(",\n");
  let index = (0..128).map(|i| format!("k{i}:{},", (i + 3) % 128)).collect::<String>();
  let inverse =
    (0..128).step_by(2).map(|i| format!(r#"{}:"k{i}","#, (i + 3) % 128)).collect::<String>();
  let gap = " ".repeat(32768);
  let source = format!(
    "{gap}show(__indexPair); const codes={{forward:{{{index}}},back:{{{inverse}}}}};keep(codes);"
  );
  let compact =
    do_tree_shake(source.clone()).replace(&keys, "\tkeys").replace(&"10".repeat(64), "flags");
  assert_snapshot!(compact, @r#"
show(__indexPair);
const codes = { ...__indexPair_0([
	keys
], 3, "flags", "forward", "back") };
keep(codes);
function __indexPair_0(a, k, m, x, y) {
	let t = { __proto__: null }, r = { __proto__: null };
	for (let i = 0; i < a.length; i++) {
		t[a[i]] = k;
		if (m[i] === "1") r[k] = a[i];
		if (++k === a.length) k = 0;
	}
	return {
		[x]: { ...t },
		[y]: { ...r }
	};
}
"#);

  // Below half coverage, one flag per forward key costs too much.
  assert!(!do_tree_shake(source.replace(r#"3:"k0","#, "")).contains("function __indexPair"));
  for first in ["k0:4", "k0:read()", "__proto__:3", "[name()]:3"] {
    assert!(!do_tree_shake(source.replace("k0:3", first)).contains("function __indexPair"));
  }
  for back in [r#"3:"other""#, r#""03":"k0""#, r#"3:"k0",3:"k0""#, "3:read()"] {
    assert!(!do_tree_shake(source.replace(r#"3:"k0""#, back)).contains("function __indexPair"));
  }
}

fn compact_layout(source: &str) -> String {
  let gap = "g".repeat(65536);
  let data = "d".repeat(128);
  let input = source.replace("gap", &gap).replace("data", &data);
  do_tree_shake(input).replace(&gap, "gap").replace(&data, "data")
}

#[test]
fn group_distant_declarations_preserves_initialization_order() {
  let source = r#"show(later);
    function first() {
      read("data");
      return 1;
    }
    pause("gap");
    function later() {
      read("data");
      return 2;
    }
    show(first);"#;
  assert_snapshot!(compact_layout(source), @r#"
show(later);
function first() {
	read("data");
	return 1;
}
function later() {
	read("data");
	return 2;
}
pause("gap");
show(first);
"#);
}

#[test]
fn group_distant_callbacks_preserves_argument_order_and_names() {
  let source = r#"show(__callbacks);
    const a = register(function() {
      log("data");
    }, next());
    pause("gap");
    const b = register(() => {
      log("data");
    }, next());
    show(a, b);"#;
  assert_snapshot!(compact_layout(source), @r#"
show(__callbacks);
const __callbacks_0 = [function() {
	log("data");
}, () => {
	log("data");
}];
const a = register(__callbacks_0[0], next());
pause("gap");
const b = register(__callbacks_0[1], next());
show(a, b);
"#);
  let nearby = compact_layout(&source.replace("gap", "near"));
  assert_snapshot!(nearby, @r#"
show(__callbacks);
const a = register(function() {
	log("data");
}, next());
pause("near");
const b = register(() => {
	log("data");
}, next());
show(a, b);
"#);
  for other in [
    format!("// @script\n{source}"),
    format!("// @no-advanced\n{source}"),
    format!(r#"eval("use()"); {source}"#),
    format!("function repeat() {{ {source} }} publish(repeat);"),
  ] {
    assert!(!compact_layout(&other).contains("const __callbacks"));
  }
}

#[test]
fn frequent_data_keys_preserve_special_properties() {
  let source = r#"keep($a, {data: run()}, {"data": 1}, {data: x}, "gap");
    keep({data: y}, {data: 2}, {data: run()}, "gap");
    keep({data: function() {}}, {get data() {}}, {["data"]: 2});"#;
  assert_snapshot!(compact_layout(source), @r#"
const $a_0 = "gap", $b = "data";
keep($a, { [$b]: run() }, { [$b]: 1 }, { [$b]: x }, $a_0);
keep({ [$b]: y }, { [$b]: 2 }, { [$b]: run() }, $a_0);
keep({ data: function() {} }, { get data() {} }, { ["data"]: 2 });
"#);
  assert_snapshot!(compact_layout(&source.replace("gap", "near")), @r#"
keep($a, { data: run() }, { "data": 1 }, { data: x }, "near");
keep({ data: y }, { data: 2 }, { data: run() }, "near");
keep({ data: function() {} }, { get data() {} }, { ["data"]: 2 });
"#);
}

#[test]
fn repeated_proto_keys_still_set_the_prototype() {
  let source = r#"keep({__proto__: proto}, "gap");"#.repeat(12);
  let output = compact_layout(&source);
  let mut lines: Vec<_> = output.lines().collect();
  lines.dedup();
  assert_snapshot!(lines.join("\n"), @r#"
const $a = "gap";
keep({ __proto__: proto }, $a);
"#);
}

#[test]
fn group_method_objects_keeps_home_objects_and_argument_order() {
  let source = r#"const a = hold({ first() {
      log("data");
      return super.x;
    } }, next());
    pause("gap");
    const b = hold({ __proto__() {
      log("data");
      return this.x;
    } }, next());
    show(a, b);"#;
  let text = "x".repeat(4096);
  let compact = |s: &str| compact_layout(&s.replace("data", &text)).replace(&text, "data");
  let grouped = compact(source);
  assert_snapshot!(grouped, @r#"
const __callbacks = [{ first() {
	log("data");
	return super.x;
} }, { __proto__() {
	log("data");
	return this.x;
} }];
const a = hold(__callbacks[0], next());
pause("gap");
const b = hold(__callbacks[1], next());
show(a, b);
"#);
  // Large source spans can still contain small retained methods.
  assert_eq!(compact(&source.replace("log(", &format!("{}log(", " ".repeat(32768)))), grouped);
  assert_snapshot!(compact(&source.replace("first()", "[key()]()")), @r#"
const a = hold({ [key()]() {
	log("data");
	return super.x;
} }, next());
pause("gap");
const b = hold({ __proto__() {
	log("data");
	return this.x;
} }, next());
show(a, b);
"#);
  for replacement in ["...other, first()", "x: next(), first()", "get first()"] {
    assert!(!compact(&source.replace("first()", replacement)).contains("__callbacks"));
  }
}

#[test]
fn switch_return_tables_keep_effects_and_gaps() {
  let run = |src: &str| {
    let cases = r#"case 0: return "zero"; case 1: return 42; case 2: return null;
       case 3: return true; case 4: return false; case 5: return 15n;
       case 6: return "six"; case 8: return 7;"#;
    do_tree_shake(format!("{}{}", " ".repeat(32768), src.replace("CASES", cases)))
      .replace(",\n\t", ", ")
  };
  let simple = "publish(x => { switch (x) { CASES } });";
  assert_snapshot!(run(simple), @r#"
const __results = [
	"zero", 42, null, true, false, 15n, "six", void 0, 7
];
publish((x) => {
	return __lookup(x, __results);
});
function __lookup(x, a) {
	if (typeof x === "number" && x >>> 0 === x && x < a.length) return a[x];
}
"#);
  assert_snapshot!(run("hold(function pick(x, __key) {
     switch (x) {
       CASES
       case 9: log(x = mutate(), x); return 'old';
       case 10: if (stop()) break; return 9;
       case 11: return /foo/g;
       case 12: break;
       case 13: throw fail();
     }
  });"), @r#"
const __results = [
	"zero", 42, null, true, false, 15n, "six", void 0, 7, "old", void 0, void 0, void 0, void 0
];
hold(function pick(x, __key) {
	const __key_0 = x;
	switch (__key_0) {
		case 9:
			log(x = mutate(), x);
			break;
		case 10:
			if (stop()) break;
			return 9;
		case 11: return /foo/g;
		case 13: throw fail();
	}
	return __lookup(__key_0, __results);
});
function __lookup(x, a) {
	if (typeof x === "number" && x >>> 0 === x && x < a.length) return a[x];
}
"#);
  // An async generator must preserve the implicit completion on a miss.
  assert_snapshot!(run(&simple.replace("x =>", "async function* (x)")), @r#"
publish(async function* (x) {
	switch (x) {
		case 0: return "zero";
		case 1: return 42;
		case 2: return null;
		case 3: return true;
		case 4: return false;
		case 5: return 15n;
		case 6: return "six";
		case 8: return 7;
	}
});
"#);
  for other in [
    simple.replace("CASES", "CASES default: return 0;"),
    simple.replace("CASES", "CASES case 8: return 9;"),
    simple.replace("CASES", "CASES case 1e8: return 9;"),
    simple.replace("CASES", "CASES case test(): return 9;"),
    simple.replace("CASES", "CASES case 9: log();"),
    simple.replace("} });", "} log(x) });"),
    format!("export function run() {{ {simple} }}"),
    format!("// @script\n{simple}"),
    format!("// @no-advanced\n{simple}"),
    format!("eval('use()'); {simple}"),
  ] {
    assert!(!run(&other).contains("__lookup"), "{other}");
  }
}
