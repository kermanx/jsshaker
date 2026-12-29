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

#[test]
fn fresh_results_and_external_writes() {
  for source in [
    "function make(){let n=0; return ()=>++n} const a=make(), b=make(); a(); if(b()===1) log()",
    "function make(){return Symbol()} if(make()!==make()) log()",
    "let x; function f(){x=Symbol()} f(); let y=x; f(); if(x!==y) log()",
    "let n=0; function f(){n=1; if(Number('0')) n=2} f(); n=0; f(); if(n===1) log()",
    "const o={}; function f(){o.a=1} f(); o.a=0; f(); if(o.a===1) log()",
    "const o={x:1}; function f(){delete o.x} f(); o.x=1; f(); if(o.x===undefined) log()",
  ] {
    for advanced in [false, true] {
      let (code, hits) = shake(source, advanced, true);
      assert!(code.contains("log()"), "{source} -> {code}");
      assert_eq!(hits, 0, "{source}");
    }
  }
}

#[test]
fn hits_register_reads_in_callers() {
  for source in [
    "let n=1; function inner(){return n} function outer(){return inner()}
     inner(); outer(); n=2; if(outer()===2) log()",
    "let n=Number('1'); function inner(){return n} function outer(){return inner()}
     inner(); outer(); n=Number('2'); log(outer())",
    "let n=Number('1'); function inner(){return n} function outer(){n; return inner()}
     outer(); n=Number('2'); log(outer())",
  ] {
    for advanced in [false, true] {
      let (code, hits) = shake(source, advanced, true);
      assert!(hits > 0, "{source}");
      assert_eq!(code, shake(source, advanced, false).0, "{source}");
    }
  }
}

#[test]
fn existing_identities_remain_cacheable() {
  for init in ["Symbol()", "()=>123"] {
    let source = format!("const v={init}; function get(){{return v}} if(get()===get()) log()");
    let (code, hits) = shake(&source, true, true);
    assert!(code.contains("log()"), "{source} -> {code}");
    assert_eq!(hits, 1, "{source}");
  }
}

#[test]
fn exhausted_variables_can_still_change_dependencies() {
  for source in [
    "let n=0; for(let i=0;i<2;i++) n=i; function f(){return n} f(); n=2; log(f())",
    "let n=0; for(let i=0;i<2;i++) n=i; function f(){n=1} f(); n=2; f(); log(n)",
  ] {
    assert_eq!(shake(source, true, true).0, shake(source, true, false).0, "{source}");
  }
}

#[test]
fn property_queries_depend_on_mutable_receivers() {
  for source in [
    "const o={}; function has(){return Object.hasOwn(o,'x')} function outer(){return has()}
     has(); outer(); o.x=1; if(outer()) log()",
    "const o={}; function f(){return Object.keys(o).length} f(); o.x=1; if(f()) log()",
    "const o={get x(){return 1}}; function f(){return o.x} f(); delete o.x; if(f()===undefined) log()",
    "const a=[]; function f(){return Object.hasOwn(a,'0')} f(); a[0]=3; if(f()) log()",
    "const o={x:1}; if(Number('0')) delete o.x; if(Object.hasOwn(o,'x')) log()",
    "const o={}; if(Number('1')) o.x=2; if(Object.hasOwn(o,'x')) log()",
    "const o={__proto__:null}; if(Number('1')) o.x=2; if('x' in o) log()",
  ] {
    for advanced in [false, true] {
      let (code, _) = shake(source, advanced, true);
      assert!(code.contains("log()"), "{source} -> {code}");
    }
  }
}

#[test]
fn writes_can_recreate_deleted_properties() {
  for enable_fn_cache in [false, true] {
    let source = "const o={get x(){return 1}}; function f(){return o.x} f();
                  delete o.x; o.x=2; if(Object.hasOwn(o,'x') && f()===2) log()";
    let (code, _) = shake(source, true, enable_fn_cache);
    assert!(code.contains("log()"), "{source} -> {code}");

    // Deleting and recreating x puts it after y, including after another write.
    let source = "const o={x:1,y:2}; delete o.x; o.x=2; o.x=3; log(Object.keys(o).join())";
    let (code, _) = shake(source, true, enable_fn_cache);
    assert!(code.contains("delete "), "{source} -> {code}");
  }
}

#[test]
fn hits_preserve_control_dependencies_for_deferred_effects() {
  for (scope, completion, observe) in [
    ("function run()", "return 42", "const result = run(); console.log(result, value);"),
    ("for (const item of [1])", "break", "console.log(value);"),
    ("for (const item of [1])", "continue", "console.log(value);"),
  ] {
    let source = format!(
      "
      let value = 0;
      function read() {{ return value; }}
      function step() {{ value += 1; }}
      console.log(read);
      value = 0;
      step();
      {scope} {{
        try {{
          {completion};
        }} finally {{
          if (process.argv.length) step();
        }}
      }}
      {observe}
    "
    );
    let (code, hits) = shake(&source, true, true);
    assert!(hits > 0, "{completion}");
    assert!(code.contains("if (process.argv.length) step();"), "{code}");
    assert_eq!(code, shake(&source, true, false).0, "{completion}");
  }
}
