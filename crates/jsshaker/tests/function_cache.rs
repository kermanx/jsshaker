use insta::assert_snapshot;
use jsshaker::{JsShakerOptions, TreeShakeConfig, tree_shake, vfs::SingleFileFs};

fn shake(source: &str, advanced: bool, enable_fn_cache: bool) -> (String, usize) {
  let result = tree_shake(
    JsShakerOptions {
      vfs: SingleFileFs(source.into()),
      config: TreeShakeConfig {
        advanced,
        enable_fn_cache,
        enable_fn_stats: true,
        ..TreeShakeConfig::recommended()
      },
      minify_options: None,
      codegen_options: Default::default(),
      source_map: false,
    },
    SingleFileFs::ENTRY_PATH.into(),
  );
  assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
  let code = &result.codegen_return[SingleFileFs::ENTRY_PATH].code;
  (code.clone(), result.fn_stats.unwrap().overall.cache_hits)
}

fn snapshot(name: &str, source: &str, expected_hits: usize) {
  let (code, hits) = shake(source, true, true);
  assert_eq!(hits, expected_hits, "{name}");
  assert_eq!(code, shake(source, true, false).0, "{name}: cache changed output");
  assert_snapshot!(name, format!("hits: {hits}\n{code}"));
}

#[test]
fn fresh_values_are_not_reused() {
  snapshot("fresh_closure", "function make(){let n=0; return ()=>++n} const a=make(), b=make(); console.log(a(),a(),b())", 0);
  snapshot(
    "fresh_symbols_and_outer_write",
    "function make(){return Symbol()} let x; function f(){x=Symbol()} f(); let y=x; f(); console.log(make()!==make(),x!==y)",
    0,
  );
}

#[test]
fn cache_keys_follow_live_dependencies_and_object_shape() {
  snapshot(
    "outer_read",
    "let n=1; function inner(){return n} function outer(){return inner()} inner(); outer(); n=2; console.log(outer())",
    1,
  );
  snapshot(
    "deleted_property_recreated",
    "const o={x:1,y:2}; function keys(){return Object.keys(o).join()} const before=keys(); delete o.x; o.x=3; if(before!==keys()) log()",
    0,
  );
  snapshot(
    "conditional_dependency",
    "let n=0; for(let i=0;i<2;i++) n=i; function f(){return n} f(); n=2; log(f())",
    0,
  );
}

#[test]
fn stable_identity_still_hits() {
  snapshot("stable_symbol", "const v=Symbol(); function get(){return v} console.log(get()===get())", 1);
}

#[test]
fn cached_reads_keep_deferred_control_dependencies() {
  let source = "let value=0; function read(){return value} function step(){value+=1} console.log(read); value=0; step(); function run(){try{return 42} finally {if(process.argv.length) step()}} const result=run(); console.log(result,value);";
  let (code, hits) = shake(source, true, true);
  assert!(hits > 0);
  assert_eq!(code, shake(source, true, false).0);
  assert_snapshot!("deferred_finally", format!("hits: {hits}\n{code}"));
}
