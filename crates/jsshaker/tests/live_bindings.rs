use insta::assert_snapshot;
use jsshaker::{JsShakerOptions, JsShakerReturn, TreeShakeConfig, tree_shake, vfs::MultiModuleFs};

fn shake(entry: &str, modules: &[(&str, &str)]) -> JsShakerReturn {
  let files = std::iter::once(("entry.mjs", entry)).chain(modules.iter().copied());
  tree_shake(
    JsShakerOptions {
      vfs: MultiModuleFs(files.map(|(name, code)| (name.to_owned(), code.to_owned())).collect()),
      config: TreeShakeConfig { advanced: true, ..TreeShakeConfig::recommended() },
      minify_options: None,
      codegen_options: Default::default(),
      source_map: false,
    },
    "entry.mjs".to_owned(),
  )
}

#[test]
fn reads_live_binding_after_call() {
  let result = shake(
    "import {inc, v} from './dep.mjs'; inc(); console.log(v);",
    &[("dep.mjs", "export let v = 0; export function inc() { v++ }")],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    import {} from "./dep.mjs";
    console.log(1);
    "#);
}

#[test]
fn cached_reads_follow_reassigned_function_declarations() {
  let result = shake(
    "import a, {b, set} from './dep.mjs';
     function read() { return a() + b() }
     console.log(read()); set(); console.log(read());",
    &[(
      "dep.mjs",
      "export default function a() { return 0 }
       export function b() { return 1 }
       export function set() { a = () => 3; b = () => 4 }",
    )],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    import {} from "./dep.mjs";
    console.log(1);
    console.log(7);
    "#);
}

#[test]
fn default_alias_is_live_but_default_expression_is_evaluated_once() {
  let result = shake(
    "import live, {inc, before} from './bridge.mjs'; inc(); console.log(live, before);",
    &[
      (
        "bridge.mjs",
        "import {v as current} from './dep.mjs';
         export {current as default};
         export {default as before} from './dep.mjs';
         export * from './dep.mjs';",
      ),
      ("dep.mjs", "export let v = 0; export default v; export function inc() { v++ }"),
    ],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    import {} from "./bridge.mjs";
    console.log(1, 0);
    "#);
  assert!(!result.codegen_return["dep.mjs"].code.contains("export default v"));
}

#[test]
fn cyclic_import_only_reads_when_used() {
  let result = shake(
    "import {read} from './dep.mjs'; export let v = 0; v++; console.log(read());",
    &[("dep.mjs", "import {v} from './entry.mjs'; export function read() {return v}")],
  );
  assert_snapshot!(format!(
    "diagnostics: {:?}\nentry:\n{}\ndep:\n{}",
    result.diagnostics,
    result.codegen_return["entry.mjs"].code,
    result.codegen_return["dep.mjs"].code
  ));
}

#[test]
fn cyclic_read_before_initialization_throws() {
  let result = shake(
    "import './dep.mjs'; export let v = 1;",
    &[("dep.mjs", "import {v} from './entry.mjs'; v;")],
  );
  assert_snapshot!(format!(
    "diagnostics: {:?}\ndep:\n{}",
    result.diagnostics, result.codegen_return["dep.mjs"].code
  ));
}

#[test]
fn public_reexport_observes_future_writes() {
  let result = shake(
    "import {doc as current} from './dep.mjs'; export {current}; export {init} from './dep.mjs';",
    &[(
      "dep.mjs",
      "export var win, doc;
       export function init() {
         if (win !== undefined) return;
         win = window;
         doc = document;
       }",
    )],
  );
  assert_snapshot!(result.codegen_return["dep.mjs"].code);
}

#[test]
fn dynamic_imports_observe_the_initialized_caller_and_keep_their_targets() {
  let result = shake(
    "import(flag ? './a.mjs' : './b.mjs'); export const ready = true;",
    &[
      ("a.mjs", "import {ready} from './entry.mjs'; if (ready) console.log('ok');"),
      ("b.mjs", "export function then(resolve) { console.log('loaded'); resolve() }"),
    ],
  );
  assert_snapshot!(format!(
    "diagnostics: {:?}\nentry:\n{}\na:\n{}\nb:\n{}",
    result.diagnostics,
    result.codegen_return["entry.mjs"].code,
    result.codegen_return["a.mjs"].code,
    result.codegen_return["b.mjs"].code
  ));
}

#[test]
fn graph_errors_do_not_emit_partial_output() {
  let errors = ["import './missing';", "import './bad.mjs';"].map(|entry| {
    let result = shake(entry, &[("bad.mjs", "let x=")]);
    assert!(result.codegen_return.is_empty());
    result.diagnostics.into_iter().collect::<Vec<_>>().join("\n")
  });
  assert_snapshot!(errors.join("\n"), @r#"
    Cannot resolve module "./missing" from "entry.mjs"
    [bad.mjs:1:7] Unexpected token
    "#);
}

#[test]
fn hoisted_export_observes_var_before_initialization() {
  let result = shake(
    "import 'peer';
     var a = {x: 4};
     export function read(v = a?.x) { return [v, typeof a, a == null] }",
    &[],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
import "peer";
var a = { x: 4 };
export function read(v = a?.x) {
	return [
		v,
		typeof a,
		a == null
	];
}
"#);
}

#[test]
fn partial_initialization_is_visible_only_to_the_early_caller() {
  let result = shake(
    "var a = 1; step(); var b = 2; log(a + b);
     export function test() { return a && !b ? 42 : 3 }",
    &[],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
var a = 1;
step();
var b = 2;
log(3);
export function test() {
	return a && !b ? 42 : 3;
}
"#);
}

#[test]
fn reexported_namespace_exposes_anonymous_default_during_linking() {
  let result = shake(
    "export * as ns from './lib.mjs'",
    &[(
      "lib.mjs",
      "const x = 1; function f() { return x } export default function() { return f() }",
    )],
  );
  assert_snapshot!(result.codegen_return["lib.mjs"].code, @r#"
const x = 1;
function f() {
	return x;
}
export default function() {
	return f();
}
"#);
}

#[test]
fn cyclic_import_reads_hoisted_var_from_block() {
  let result = shake(
    "import './dep.mjs'; if (true) { var v = 1 } export { v };",
    &[("dep.mjs", "import {v} from './entry.mjs'; console.log(v)")],
  );
  assert_snapshot!(result.codegen_return["dep.mjs"].code, @r#"
    import {} from "./entry.mjs";
    console.log(void 0);
  "#);
}

#[test]
fn export_keeps_hoisted_var_from_unentered_loop() {
  let result = shake(
    "import {v} from './dep.mjs'; export {v};",
    &[("dep.mjs", "for (; false;) { var { v } = { v: 1 } } export {v};")],
  );
  assert_snapshot!(result.codegen_return["dep.mjs"].code, @r#"
    export { v };
    var v;
  "#);
}

#[test]
fn assigning_to_an_import_retains_the_runtime_throw() {
  let result = shake(
    "import {alias} from './bridge.mjs';
     try { alias = sideEffect() } catch (e) { console.log(e.name) }",
    &[("bridge.mjs", "export {v as alias} from './dep.mjs'"), ("dep.mjs", "export let v = 1")],
  );
  assert_snapshot!(format!(
    "entry:\n{}bridge:\n{}dep:\n{}",
    result.codegen_return["entry.mjs"].code,
    result.codegen_return["bridge.mjs"].code,
    result.codegen_return["dep.mjs"].code,
  ));
}

#[test]
fn evaluate_diamond_once_in_source_order_and_keep_namespace_effects() {
  let result = shake(
    "import './a.mjs'; import './b.mjs'; import {n} from './state.mjs'; console.log(n);",
    &[
      ("a.mjs", "export * as child from './child.mjs'; import {add} from './state.mjs'; add(1)"),
      ("b.mjs", "import {add} from './sub/../state.mjs'; add(2)"),
      ("child.mjs", "import {add} from './state.mjs'; add(3); console.log('child')"),
      ("state.mjs", "export let n = 0; export const add = p => { n = n * 10 + p }"),
    ],
  );
  assert_snapshot!(format!("{}{}", result.codegen_return["a.mjs"].code, result.codegen_return["entry.mjs"].code), @r#"
    import "./child.mjs";
    import {} from "./state.mjs";
    import "./a.mjs";
    import "./b.mjs";
    import {} from "./state.mjs";
    console.log(312);
  "#);
}

#[test]
fn unused_missing_and_conflicting_imports_still_fail_at_link_time() {
  let result = shake(
    "import {x, missing} from './barrel.mjs'; start();",
    &[
      ("barrel.mjs", "export * from './a.mjs'; export * from './b.mjs'"),
      ("a.mjs", "export const x = 7"),
      ("b.mjs", "export const x = 7"),
    ],
  );
  assert_snapshot!(format!("{}{}{}{}", result.codegen_return["entry.mjs"].code,
    result.codegen_return["barrel.mjs"].code, result.codegen_return["a.mjs"].code,
    result.codegen_return["b.mjs"].code), @r#"
    import { x, missing } from "./barrel.mjs";
    start();
    export * from "./a.mjs";
    export * from "./b.mjs";
    export const x = 7;
    export const x = 7;
    "#);
}

#[test]
fn stars_hide_conflicts_and_default_but_keep_explicit_names() {
  let result = shake(
    "import * as ns from './barrel.mjs'; log(ns.x, ns.default, ns.alias);",
    &[
      (
        "barrel.mjs",
        "export * from './a.mjs'; export * from './b.mjs'; export {x as alias} from './a.mjs'",
      ),
      ("a.mjs", "export default 1; export const x = 2"),
      ("b.mjs", "export const x = 3"),
    ],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    import {} from "./barrel.mjs";
    log(void 0, void 0, 2);
    "#);
}

#[test]
fn diamond_aliases_share_a_live_binding_while_spread_copies_its_value() {
  let result = shake(
    "import {x, bump} from './barrel.mjs'; import * as ns from './barrel.mjs';
     const copy = {...ns}; bump(); log(copy.x, x);",
    &[
      ("barrel.mjs", "export * from './a.mjs'; export * from './b.mjs'"),
      ("a.mjs", "export let x = 0; export function bump() { x++ }"),
      ("b.mjs", "import {x as y} from './a.mjs'; export {y as x}"),
    ],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    import {} from "./barrel.mjs";
    import {} from "./barrel.mjs";
    log(0, 1);
    "#);
}

#[test]
fn namespace_symbol_reads_and_readonly_mutations() {
  let result = shake(
    "import * as ns from './dep.mjs';
     console.log(ns[Symbol.toStringTag], ns[Symbol.iterator]);
     try { ns.value = rhs() } catch (e) { console.log(e.name) }
     try { delete ns.value } catch (e) { console.log(e.name) }
     try { delete ns[Symbol.toStringTag] } catch (e) { console.log(e.name) }
     delete ns.missing;",
    &[("dep.mjs", "export const value = 1; export const unused = 2;")],
  );
  assert_snapshot!(format!(
    "diagnostics: {:?}\nentry:\n{}dep:\n{}",
    result.diagnostics,
    result.codegen_return["entry.mjs"].code,
    result.codegen_return["dep.mjs"].code,
  ));
}

#[test]
fn suspended_siblings_observe_live_state() {
  let result = shake(
    "import './a.mjs'; import './b.mjs';",
    &[
      ("a.mjs", "import {set} from './state.mjs'; set(1); await 0; set(2)"),
      ("b.mjs", "import {get, v} from './state.mjs'; log(v, get());"),
      (
        "state.mjs",
        "export let v = 0; export function set(n) { v=n } export function get() { return v }",
      ),
    ],
  );
  assert_snapshot!(result.codegen_return["b.mjs"].code, @r#"
    import { get, v } from "./state.mjs";
    log(v, get());
    "#);
}

#[test]
fn importer_waiting_on_transitive_await_sees_sibling_writes() {
  let result = shake(
    "import './reader.mjs'; import './writer.mjs'",
    &[
      (
        "reader.mjs",
        "import {read, n, box, fixed} from './bridge.mjs'; Math.abs(-1); log(read(), n, box.n, fixed)",
      ),
      ("bridge.mjs", "import './pause.mjs'; export * from './state.mjs'"),
      ("pause.mjs", "await 0"),
      ("writer.mjs", "import {inc} from './state.mjs'; inc(); Math.abs=()=>log(2)"),
      (
        "state.mjs",
        "export let n=0; export const read=()=>n, box={n:0}, fixed=7; export function inc(){n++;box.n++}",
      ),
    ],
  );
  assert_snapshot!(result.codegen_return["reader.mjs"].code, @r#"
    import { read, n, box } from "./bridge.mjs";
    Math.abs(-1);
    log(read(), n, box.n, 7);
    "#);
}

#[test]
fn awaited_import_invalidates_earlier_global_reads() {
  let result = shake(
    "const read=()=>typeof Math.abs(-1); log(read()); await import('./patch.mjs'); log(read())",
    &[("patch.mjs", "Math.abs=()=>false")],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    const read = () => typeof Math.abs(-1);
    log("number");
    await import("./patch.mjs");
    log(read());
    "#);
}

#[test]
fn lazy_roots_can_load_in_either_order() {
  let modules =
    &[("read.mjs", "export const value=Object.is(1,1)"), ("write.mjs", "Object.is=()=>false")];
  let alone = shake("export const load=()=>import('./read.mjs')", modules);
  let either = shake("export const load=x=>x?import('./read.mjs'):import('./write.mjs')", modules);
  assert_snapshot!(alone.codegen_return["read.mjs"].code, @"export const value = true;");
  assert_snapshot!(either.codegen_return["read.mjs"].code, @"export const value = Object.is(1, 1);");
}

#[test]
fn lazy_siblings_can_read_before_or_without_the_writer() {
  let result = shake(
    "export const write = () => import('./write.mjs'), read = () => import('./read.mjs')",
    &[
      (
        "state.mjs",
        "import { double } from './helper.mjs';
         export let v = 1; export function set(n) { v = n } export default { n: 1 }; export const k = double(1)",
      ),
      ("helper.mjs", "export const double = n => n * 2"),
      ("write.mjs", "import box, { set } from './state.mjs'; set(3); box.n = 6"),
      ("read.mjs", "import box, { v, k } from './state.mjs'; log(v, box.n, k + 1)"),
    ],
  );
  assert_snapshot!(
    format!("write:\n{}read:\n{}", result.codegen_return["write.mjs"].code, result.codegen_return["read.mjs"].code),
    @r#"
    write:
    import box, { set } from "./state.mjs";
    set(3);
    box.n = 6;
    read:
    import box, { v } from "./state.mjs";
    log(v, box.n, 3);
    "#);
}

#[test]
fn lazy_imports_can_reach_already_initialized_static_dependencies() {
  let result = shake(
    "export { set } from './state.mjs'; export const load = () => import('./read.mjs')",
    &[
      (
        "state.mjs",
        "import { initial } from './init.mjs'; export let v = initial; export const set = x => v = x",
      ),
      ("init.mjs", "export const initial = 1"),
      ("read.mjs", "import { v } from './state.mjs'; log(v)"),
    ],
  );
  assert_snapshot!(result.codegen_return["read.mjs"].code, @r#"
    import { v } from "./state.mjs";
    log(v);
    "#);
}

#[test]
fn dynamically_discovered_suspension_preserves_shared_bindings() {
  let result = shake(
    "await Promise.all([import('./a.mjs'), import('./b.mjs')])",
    &[
      ("a.mjs", "import {gate, v} from './state.mjs'; await gate; log(v)"),
      ("b.mjs", "import {ready} from './state.mjs'; ready()"),
      (
        "state.mjs",
        "export let v = 0, ready; export const gate = new Promise(r => ready = () => r(++v))",
      ),
    ],
  );
  assert_snapshot!(result.codegen_return["a.mjs"].code, @r#"
    import { gate, v } from "./state.mjs";
    await gate;
    log(v);
    "#);
}

#[test]
fn async_default_keeps_its_value_and_sync_neighbors_still_fold() {
  let result = shake(
    "import f from './a.mjs'; import {n} from './b.mjs'; f(n);",
    &[
      ("a.mjs", "await 0; const show = v => log(v); export default show;"),
      ("b.mjs", "async function later() { await 0 } export const n = 42;"),
    ],
  );
  assert_snapshot!(format!("{}{}",result.codegen_return["entry.mjs"].code,result.codegen_return["a.mjs"].code), @r#"
    import f from "./a.mjs";
    import {} from "./b.mjs";
    f(42);
    await 0;
    const show = (v) => log(v);
    export default show;
    "#);
}

#[test]
fn cyclic_call_can_use_a_generated_optional_chain_helper_before_evaluation() {
  let result = shake(
    "import './dep.mjs'; export function test(x) { (x ? {v:1} : void 0)?.[(log('hit'), 'v')] }",
    &[("dep.mjs", "import {test} from './entry.mjs'; test(globalThis.flag)")],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"function __non_nullish__(v) {
	return v !== null && v !== void 0;
}
import "./dep.mjs";
export function test(x) {
	__non_nullish__(x ? {} : void 0) && log("hit");
}
"#);
}

fn emitted_paths(result: &JsShakerReturn) -> String {
  let mut paths = result.codegen_return.keys().map(String::as_str).collect::<Vec<_>>();
  paths.sort_unstable();
  paths.join(" ")
}

#[test]
fn dynamic_import_follows_reexported_literal_writes_after_suspension() {
  let result = shake(
    "import {path} from './relay.mjs'; await import('./change.mjs'); await import(path)",
    &[
      ("relay.mjs", "export {target as path} from './state.mjs'"),
      ("state.mjs", "export let target = './a.mjs'; export function next(){target='./b.mjs'}"),
      ("change.mjs", "import {next} from './state.mjs'; next()"),
      ("a.mjs", "log('a')"),
      ("b.mjs", "log('b')"),
      ("unused.mjs", "log('unused')"),
    ],
  );
  assert_snapshot!(format!("{}\n{}", emitted_paths(&result), result.codegen_return["entry.mjs"].code), @r#"
    a.mjs b.mjs change.mjs entry.mjs relay.mjs state.mjs
    import { path } from "./relay.mjs";
    await import("./change.mjs");
    await import(path);
    "#);
}

#[test]
fn local_urls_can_evaluate_one_file_with_independent_bindings() {
  let files = &[("state.mjs", "export let n=1; export function inc(){n++}")];
  let distinct = shake(
    "import {n,inc} from './state.mjs?a'; import {n as other} from './state.mjs#b'; inc(); log(n,other)",
    files,
  );
  let same = shake(
    "import {n} from './state.mjs?a'; import {inc} from './state.mjs?a'; inc(); log(n)",
    files,
  );
  assert_snapshot!(format!(
    "{}\n{}{}",
    emitted_paths(&distinct),
    distinct.codegen_return["entry.mjs"].code,
    same.codegen_return["entry.mjs"].code,
  ), @r#"
    entry.mjs state.mjs
    import { n, inc } from "./state.mjs?a";
    import { n as other } from "./state.mjs#b";
    inc();
    log(n, other);
    import {} from "./state.mjs?a";
    import {} from "./state.mjs?a";
    log(2);
    "#);
}

#[test]
fn indexed_url_paths_keep_the_original_requests() {
  let files = &[("dep.mjs", "export const n=1"), ("other.mjs", "")];
  let literal = shake(
    "await import('./dir/%2e%2e/%64ep.mjs'); await import('./dep.mjs?next=/../other.mjs')",
    files,
  );
  let template = shake("import(`./${name}.mjs?rev=7`)", files);
  let remote = shake("import(`https://example.com/${name}.mjs?rev=7`)", files);
  assert_snapshot!(format!(
    "{}\n{}{}\n{}",
    emitted_paths(&literal),
    literal.codegen_return["entry.mjs"].code,
    emitted_paths(&template),
    emitted_paths(&remote),
  ), @r#"
    dep.mjs entry.mjs
    await import("./dir/%2e%2e/%64ep.mjs");
    await import("./dep.mjs?next=/../other.mjs");
    dep.mjs entry.mjs other.mjs
    entry.mjs
    "#);
}

#[test]
fn dynamic_templates_can_escape_static_directories() {
  let files = &[
    ("locale/en/entry-main.mjs", ""),
    ("locale/en/other.mjs", ""),
    ("extra/en/entry-main.mjs", ""),
    ("locale/not-entry-main.js", ""),
  ];
  // lang = "../extra/en" replaces the prefix. variant = "a/../other"
  // removes the "entry-" component even if lang is just "en".
  // variant = "a/../../not-entry-main.js?rev=" also swallows the .mjs suffix.
  let unknown = shake("import(`./locale/${lang}/entry-${variant}.mjs`)", files);
  let known = shake("const lang = '../extra/en'; import(`./locale/${lang}/entry-main.mjs`)", files);
  let extensionless = shake(
    "import(`./${name}/entry-main`)",
    &[("locale/entry-main.js", ""), ("other.cjs", ""), ("asset.json", "{}")],
  );
  assert_snapshot!(format!(
    "{}\n{}\n{}",
    emitted_paths(&unknown), emitted_paths(&known), emitted_paths(&extensionless)
  ), @"
    entry.mjs extra/en/entry-main.mjs locale/en/entry-main.mjs locale/en/other.mjs locale/not-entry-main.js
    entry.mjs extra/en/entry-main.mjs
    entry.mjs locale/entry-main.js other.cjs
  ");
}

#[test]
fn invalid_paths_only_reject_the_requested_import() {
  let lazy = shake(
    "import('./?rev').catch(report); import('./%00bad.mjs').catch(report); import('./lazy.mjs')",
    &[("lazy.mjs", "import './assets/' with {type:'json'}")],
  );
  let eager = shake("import './assets/'", &[]);
  assert_snapshot!(format!(
    "{}{}{}",
    lazy.codegen_return["entry.mjs"].code,
    lazy.codegen_return["lazy.mjs"].code,
    eager.diagnostics.first().unwrap(),
  ), @r#"
    import("./?rev").catch(report);
    import("./%00bad.mjs").catch(report);
    import("./lazy.mjs");
    import "./assets/" with { type: "json" };
    Module path "./assets/" names a directory
    "#);
}

#[test]
fn lazy_link_errors_belong_to_the_requested_import() {
  let result = shake(
    "import(`./mods/${name}.mjs`).catch(report)",
    &[
      ("mods/good.mjs", "export const value=3"),
      ("mods/bad.mjs", "import './missing.mjs';"),
      ("mods/data.mjs", "import './missing.json' with {type:'json'}"),
      ("mods/invalid.mjs", "let x="),
      ("mods/duplicate.mjs", "let x;let x;"),
    ],
  );
  let outputs = &result.codegen_return;
  assert_snapshot!(format!(
    "{:?}\n{}{}{}{}{}\n{}",
    result.diagnostics,
    outputs["entry.mjs"].code,
    outputs["mods/good.mjs"].code,
    outputs["mods/bad.mjs"].code,
    outputs["mods/data.mjs"].code,
    outputs["mods/invalid.mjs"].code,
    outputs["mods/duplicate.mjs"].code,
  ), @r#"
    {}
    import(`./mods/${name}.mjs`).catch(report);
    export const value = 3;
    import "./missing.mjs";
    import "./missing.json" with { type: "json" };
    let x=
    let x;let x;
    "#);
}

#[test]
fn dynamic_import_fallback_preserves_possible_targets_and_runtime_rejections() {
  let result = shake(
    "import './a.mjs'; import('./missing.mjs').catch(report); import(choose())",
    &[
      ("a.mjs", "export const name = 'a'"),
      ("b.mjs", "import './not-installed.mjs'"),
      ("data.txt", "not a module"),
      ("syntax.mjs", "const broken="),
    ],
  );
  assert_snapshot!(format!(
    "diagnostics: {:?}\n{}\n{}{}{}",
    result.diagnostics,
    emitted_paths(&result),
    result.codegen_return["entry.mjs"].code,
    result.codegen_return["a.mjs"].code,
    result.codegen_return["syntax.mjs"].code,
  ), @r#"
    diagnostics: {}
    a.mjs b.mjs entry.mjs syntax.mjs
    import "./a.mjs";
    import("./missing.mjs").catch(report);
    import(choose());
    export const name = "a";
    const broken=
    "#);
}

#[test]
fn long_dynamic_import_chain_drains_once_even_with_a_back_edge() {
  let modules: Vec<_> = (0..1001)
    .map(|i| (format!("{i}.mjs"), format!("import('./{}.mjs')", (i + 1) % 1001)))
    .collect();
  let files: Vec<_> = modules.iter().map(|(name, code)| (name.as_str(), code.as_str())).collect();
  let result = shake("import('./0.mjs')", &files);
  assert_snapshot!(
    format!("{} files, last edge: {}", result.codegen_return.len(), result.codegen_return["1000.mjs"].code),
    @r#"1002 files, last edge: import("./0.mjs");"#
  );
}

#[test]
fn builtin_reentry_in_a_dependency_emits_no_partial_graph() {
  let result = shake(
    "import './dep.mjs'; export const value = 42",
    &[(
      "dep.mjs",
      "const apply = (() => {}).apply, args = [apply, null];
                   args[1] = args; apply.apply(apply, args)",
    )],
  );
  assert_snapshot!(
    format!("{} files, {:?}", result.codegen_return.len(), result.diagnostics),
    @r#"0 files, {"Analysis exceeded the maximum call depth of 256"}"#
  );
}

#[test]
fn escaping_binding_invalidates_earlier_callback_reads() {
  let result = shake(
    "export let value = 0; register(() => value); export const adjust = () => value = 2",
    &[],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    export let value = 0;
    register(() => value);
    export const adjust = () => value = 2;
    "#);
}

#[test]
fn expose_all_exports_before_analyzing_their_bodies() {
  let result = shake(
    "export * as helpers from './lib.mjs'",
    &[("lib.mjs", "export const f=()=>1; export const g=()=>f()")],
  );
  assert_snapshot!(result.codegen_return["lib.mjs"].code, @r#"
    export const f = () => 1;
    export const g = () => f();
    "#);

  let result = shake(
    "export * from './lib.mjs'; await tick()",
    &[(
      "lib.mjs",
      "export function __values(x){return x}
       export function __asyncValues(x){return typeof __values==='function'?__values(x):x.fallback()}",
    )],
  );
  assert_snapshot!(result.codegen_return["lib.mjs"].code, @r#"export function __values(x) {
	return x;
}
export function __asyncValues(x) {
	return typeof __values === "function" ? __values(x) : x.fallback();
}
"#);
}

#[test]
fn repeated_imported_calls_keep_only_invariant_arguments() {
  let result = shake(
    "import { report } from './dep.mjs';
     function run() {
       for (const n of [1,2,3,4,5,6,7,8,9]) {
         const id = n, timeout = 120000;
         report(id, timeout);
       }
     }
     run()",
    &[("dep.mjs", "export function report(id, timeout) { log(id, timeout) }")],
  );
  assert_snapshot!(result.codegen_return["dep.mjs"].code, @"export function report(id) {
	log(id, 12e4);
}");
}

#[test]
fn implicit_super_forwards_values_across_modules() {
  // A logical argument bypasses the call cache and reaches the implicit super call intact.
  let result = shake(
    "import { make } from './dep.mjs';
     const choices=[make(),make(),make(),make(),make(),make(),make(),make(),make()];
     const timeout=120000, flag=choose();
     function run() {
       for (const Derived of choices) new Derived(timeout, flag || true);
     }
     run()",
    &[(
      "dep.mjs",
      "class Base { constructor(ms) { log(ms) } }
       export function make() { return class extends Base {} }",
    )],
  );
  let call = result.codegen_return["entry.mjs"]
    .code
    .lines()
    .find(|line| line.contains("new Derived("))
    .unwrap();
  assert_snapshot!(call.trim(), @"for (const Derived of choices) new Derived(12e4);");
}

#[test]
fn imported_reader_follows_a_writer_published_before_initialization() {
  let result = shake(
    "import {read} from './dep.mjs'; const before=read(); log(before); fire(); log(read())",
    &[("dep.mjs", "register(v => state = v); let state = 0; export function read(){return state}")],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    import { read } from "./dep.mjs";
    log(0);
    fire();
    log(read());
    "#);
}

#[test]
fn source_imports_keep_required_bindings_and_host_sources() {
  let result = shake(
    "import source mod from './mod.wasm';
     import.source('./other.wasm');",
    &[("other.wasm", "not JavaScript")],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    import source mod from "./mod.wasm";
    import.source("./other.wasm");
    "#);
}

#[test]
fn deferred_access_can_change_a_shared_binding() {
  let result = shake(
    "import defer * as ns from './lazy.mjs';
     import { x } from './state.mjs';
     log(x); ns.start; if (x) import('./late.mjs');",
    &[
      ("lazy.mjs", "import { set } from './state.mjs'; set(); export const start = 0;"),
      ("state.mjs", "export let x = 0; export function set() { x = 1 }"),
      ("late.mjs", "log('loaded')"),
    ],
  );
  assert_snapshot!(format!("{}{}", result.codegen_return["entry.mjs"].code,
    result.codegen_return["late.mjs"].code), @r#"
    import defer * as ns from "./lazy.mjs";
    import { x } from "./state.mjs";
    log(x);
    ns.start;
    if (x) import("./late.mjs");
    log("loaded");
    "#);
}

#[test]
fn unused_deferred_namespace_keeps_the_import_form() {
  let result = shake("import defer * as ns from 'pkg' with { type: 'json' };", &[]);
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"import defer * as ns from "pkg" with { type: "json" };"#);
}

#[test]
fn external_reexports_may_be_uninitialized_when_read() {
  let result = shake(
    "import d, { x } from './bridge.mjs';
     import * as ns from './bridge.mjs';
     check(() => { typeof x; d; ns.x; ns[key]; });",
    &[("bridge.mjs", "import d from 'dep'; export { d as default }; export { x } from 'dep';")],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
import d, { x } from "./bridge.mjs";
import * as ns from "./bridge.mjs";
check(() => {
	typeof x;
	d;
	ns.x;
	ns[key];
});
"#);
}

#[test]
fn async_cycle_keeps_reads_before_initialization() {
  let result = shake(
    "import d, { x as live } from './entry.mjs';
     check(() => { d; typeof live; });
     export default await fetchValue(); export const x = 1;
     d; live;",
    &[],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
import d, { x as live } from "./entry.mjs";
check(() => {
	d;
	typeof live;
});
export default await fetchValue();
export const x = 1;
"#);
}

#[test]
fn attributed_requests_do_not_alias_ordinary_imports() {
  let result = shake(
    "import data from './dep.mjs' with {type: 'json'};
     import {v} from './dep.mjs' with {}; log(v);",
    &[("dep.mjs", "export const v = 7;")],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    import data from "./dep.mjs" with { type: "json" };
    import {} from "./dep.mjs" with {};
    log(7);
    "#);
}

#[test]
fn json_assets_and_missing_host_requests() {
  let result = shake(
    "import data from './a.json' with {type: 'json'}; import './a.json'; log(data.x);",
    &[("a.json", r#"{"x":1}"#)],
  );
  assert_snapshot!(format!("{}\n{}", emitted_paths(&result), result.codegen_return["entry.mjs"].code), @r#"
    entry.mjs
    import data from "./a.json" with { type: "json" };
    import "./a.json";
    log(data.x);
    "#);
  let missing = shake("import './missing.json' with {type:'json'}", &[]);
  assert_snapshot!(missing.diagnostics.first().unwrap(), @r#"Cannot resolve module "./missing.json" from "entry.mjs""#);
}

#[test]
fn named_reexports_keep_attributes_without_shadowing_free_names() {
  let result = shake(
    "export { default as data } from './a.json' with {type:'json'}; log(__jsshaker_reexport_0);",
    &[("a.json", r#"{"x":1}"#)],
  );
  assert_snapshot!(result.codegen_return["entry.mjs"].code, @r#"
    import { default as __jsshaker_reexport_1 } from "./a.json" with { type: "json" };
    export { __jsshaker_reexport_1 as data };
    log(__jsshaker_reexport_0);
    "#);
}

#[test]
fn dynamic_options_preserve_runtime_checks_and_possible_js_targets() {
  let files = &[("a.mjs", "export const a = 1"), ("data.json", r#"{"x":1}"#)];
  let js = shake("import(filename(), options()); import('./data.json', options());", files);
  let json = shake("import(filename(), {with:{type:'json'}})", files);
  let entry =
    |r: &JsShakerReturn| format!("{}\n{}", emitted_paths(r), r.codegen_return["entry.mjs"].code);
  assert_snapshot!(format!("{}{}", entry(&js), entry(&json)), @r#"
    a.mjs entry.mjs
    import(filename(), options());
    import("./data.json", options());
    entry.mjs
    import(filename(), { with: { type: "json" } });
    "#);
}

#[test]
fn deferred_graph_skips_json_candidates_but_links_literal_js_requests() {
  let result = shake(
    "import defer * as lazy from './lazy.mjs';
     import('./used.mjs', undefined); import(path(), {with: {type:'json'}});",
    &[("lazy.mjs", ""), ("used.mjs", "export const a=1"), ("other.mjs", "export const b=2")],
  );
  assert_snapshot!(emitted_paths(&result), @"entry.mjs lazy.mjs used.mjs");
}

#[test]
fn opaque_candidates_retain_reexport_attributes() {
  let result = shake(
    "import(path())",
    &[("other.mjs", "export {default} from './data.json' with {type:'json'}")],
  );
  assert_snapshot!(result.codegen_return["other.mjs"].code, @r#"
    import { default as __jsshaker_reexport_0 } from "./data.json" with { type: "json" };
    export { __jsshaker_reexport_0 as default };
    "#);
}

#[test]
fn redeclaration_keeps_the_requested_export_and_the_last_initializer() {
  let result = shake(
    "import {x} from './state.mjs'; await 0; log(x)",
    &[("state.mjs", "export var x=1, y=4; var x=2, y=3")],
  );
  assert_snapshot!(result.codegen_return["state.mjs"].code, @"
  export var x;
  var x = 2;
  ");
}

#[test]
fn dynamic_import_follows_redeclarations_and_loop_writes() {
  let paths = |write: &str| {
    let state = format!("var path='./a.mjs'; {write} export {{path}}");
    emitted_paths(&shake(
      "import {path} from './state.mjs'; await 0; await import(path)",
      &[("state.mjs", &state), ("a.mjs", ""), ("b.mjs", ""), ("c.mjs", "")],
    ))
  };
  assert_snapshot!(paths("var path='./b.mjs'; var path;"), @"a.mjs b.mjs entry.mjs state.mjs");
  assert_snapshot!(paths("for (var path of items) {}"), @"a.mjs b.mjs c.mjs entry.mjs state.mjs");
}
