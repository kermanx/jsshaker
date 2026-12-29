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

#[test]
fn function_declaration_spans_survive_tree_shake() {
  let result = tree_shake(
    JsShakerOptions {
      vfs: SingleFileFs(
        "function plain() {}\nconst arrow = () => 1;\nconst object = { method() {}, get value() { return 2; } };\nclass Box { method() {} }"
          .into(),
      ),
      config: TreeShakeConfig {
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

  // The public call has returned, so function declaration metadata outlives the AST arena.
  let mut declarations: Vec<_> = result
    .fn_stats
    .unwrap()
    .overall
    .function_declarations
    .into_iter()
    .map(|declaration| format!("{declaration:?}"))
    .collect();
  declarations.sort();
  assert_snapshot!(declarations.join("\n"), @r#"
    ArrowFunctionExpression(34-41)
    ClassConstructor(102-127)
    Function(0-19)
    Function(120-125)
    Function(66-71)
    Function(82-98)
    "#);
}

fn cached(source: &str) -> String {
  assert_eq!(shake(source, false, true).0, shake(source, false, false).0, "{source}");
  let (code, hits) = shake(source, true, true);
  assert_eq!(code, shake(source, true, false).0, "{source}");
  format!("hits: {hits}\n{code}")
}

#[test]
fn fresh_and_shared_identities() {
  assert_snapshot!(cached(
    "function make(){let n=0; return ()=>++n}
     const a=make(), b=make(); console.log(a(),a(),b())"
  ), @"hits: 0\nconsole.log(1, 2, 1);");
  assert_snapshot!(cached(
    "function make(){return Symbol()} let x; function f(){x=Symbol()}
     f(); let y=x; f(); console.log(make()!==make(),x!==y)"
  ), @"hits: 0\nconsole.log(true, true);");
  assert_snapshot!(cached(
    "const v=Symbol(), f=()=>123;
     function get(){return v} function fn(){return f}
     console.log(get()===get(),fn()===fn())"
  ), @"hits: 2\nconsole.log(true, true);");
}

#[test]
fn cache_hits_propagate_reads() {
  assert_snapshot!(cached(
    "let n=1; function inner(){return n} function outer(){return inner()}
     inner(); outer(); n=2; console.log(outer())"
  ), @"hits: 1\nconsole.log(2);");
  assert_snapshot!(cached(
    "const o={}; function set(){o.a=1} set(); o.a=0; set(); console.log(o.a)"
  ), @"hits: 0\nconsole.log(1);");
  assert_snapshot!(
    "conditional_dependency",
    cached("let n=0; for(let i=0;i<2;i++) n=i; function f(){return n} f(); n=2; log(f())")
  );
}

#[test]
fn object_shape_changes_invalidate_reads() {
  assert_snapshot!(
    "deleted_property_recreated",
    cached(
      "const o={x:1,y:2}; function keys(){return Object.keys(o).join()}
     const before=keys(); delete o.x; o.x=3; if(before!==keys()) log()"
    )
  );
  assert_snapshot!(
    "shape_reads",
    cached(
      "const o={get x(){return 1}}, a=[];
     function get(){return o.x} function has(){return Object.hasOwn(o,'x')}
     function empty(){return !Object.hasOwn(a,'0')}
     log(get(),has(),empty()); delete o.x; a[0]=3;
     log(get(),has(),empty()); o.x=2; log(get(),has())"
    )
  );
  assert_snapshot!(
    "uncertain_own_property",
    cached("const o={x:1}; if(flag) delete o.x; if(Object.hasOwn(o,'x')) log(o.x)")
  );
}

#[test]
fn hits_preserve_control_dependencies_for_deferred_effects() {
  assert_snapshot!(
    "deferred_finally",
    cached(
      "let value=0; function read(){return value} function step(){value+=1}
     console.log(read); value=0; step();
     function run(){try{return 42} finally {if(process.argv.length) step()}}
     const result=run();
     for(const x of [0,1]) {
       try { if(x) break; continue } finally { if(process.argv.length) step() }
     }
     console.log(result,value)"
    )
  );
}

#[test]
fn replayed_callees_do_not_escape() {
  assert_snapshot!(
    "replayed_callees",
    cached(
      "let n=0; var a=x=>{if(!x)n++;log(x)}, b=x=>{if(!x)n--;log(x)};
            function both(){a(1);b(2)} function outer(){both()}
            both(); outer(); log(n)"
    )
  );
}

#[test]
fn union_arguments_reuse_the_same_call_in_either_order() {
  assert_snapshot!(cached(
    "function size(key) { return key.length }
     console.log(size(a ? 'A' : 'B'), size(b ? 'B' : 'A'), size(c ? 'A' : 'CC'))"
  ), @r#"hits: 1
function size(key) {
	return key.length;
}
console.log(1, 1, size(c ? "A" : "CC"));"#);
}

#[test]
fn cached_key_reads_link_strings_by_text() {
  assert_snapshot!(
    "cached_key_reads",
    cached(
      "let n = 1;
     function read(key) { const box = { A: 'alpha', B: 'bravo' }; return n + box[key] }
     log(read(a ? 'A' : 'B')); n = 2;
     log(read(b ? 'B' : 'A'), read(c ? 'A' : 'B'))"
    )
  );
  assert_snapshot!(
    "cached_captured_key",
    cached(
      "let key = a ? 'A' : 'B';
     function read() { return { A: 1, B: 2 }[key] }
     log(read()); key = b ? 'B' : 'A'; log(read())"
    )
  );
}

#[test]
fn builtin_properties_can_be_overridden() {
  assert_snapshot!(cached(
    "const read=()=>Object.is(1,1); log(read()); register(()=>log(read()));
     Object.is=()=>false; log(read())"
  ), @r#"
    hits: 1
    const read = () => Object.is(1, 1);
    log(true);
    register(() => log(read()));
    Object.is = () => false;
    log(read());
    "#);
  assert_snapshot!(cached(
    "const f=Object.create; register(()=>log(f.call(null,null,3)));
     f.call=(...args)=>args.length; log({...f}.call)"
  ), @r#"
    hits: 0
    const f = Object.create;
    register(() => log(f.call(null, null, 3)));
    f.call = (...args) => args.length;
    log({ ...f }.call);
    "#);
  assert_snapshot!(cached(
    "const f=Object.create; Object.defineProperty(f,'apply',{value:(...xs)=>xs.length});
     log(f.apply(null,[null],3)); replace(Object); log(Object.create(null,{},3))"
  ), @r#"
    hits: 0
    const f = Object.create;
    Object.defineProperty(f, "apply", { value: (...xs) => xs.length });
    log(f.apply(null, [null], 3));
    replace(Object);
    log(Object.create(null, {}, 3));
    "#);
}

#[test]
fn writable_global_namespaces() {
  assert_snapshot!(cached(
    "const m=Math, read=()=>typeof m.abs(-1); log(read()); register(()=>log(read()));
     m.abs=()=>false; log(read())"
  ), @r#"
    hits: 2
    const m = Math, read = () => typeof m.abs(-1);
    log("number");
    register(() => log(read()));
    m.abs = () => false;
    log(read());
    "#);
  assert_snapshot!(cached(
    "const m=Math, abs=m.abs; delete m.abs; log(typeof Math.abs,abs(-1));
     const j=JSON; j.parse=()=>log(3); JSON.parse('0')"
  ), @r#"
    hits: 0
    const m = Math, abs = m.abs;
    delete m.abs;
    log(typeof Math.abs, abs(-1));
    const j = JSON;
    j.parse = () => log(3);
    JSON.parse("0");
    "#);
  assert_snapshot!(cached(
    "expose(Math); Math.abs(-1); log(typeof Math.abs(-1))"
  ), @r#"
    hits: 0
    expose(Math);
    Math.abs(-1);
    log(typeof Math.abs(-1));
    "#);
  assert_snapshot!(cached(
    "Object.defineProperty(Math,'abs',{get(){log(1);return ()=>false}});log(typeof Math.abs(-1))"
  ), @r#"
hits: 0
Object.defineProperty(Math, "abs", { get() {
	log(1);
	return () => false;
} });
log(typeof Math.abs(-1));"#);
}

#[test]
fn global_replacement_invalidates_deferred_reads() {
  assert_snapshot!(cached(
    "const initial=Math, read=()=>typeof Math.abs(-1);
     log(read()); register(()=>log(read()));
     if(flag) Math={abs:()=>false}; log(read(),initial.abs(-1))"
  ), @r#"
    hits: 2
    const initial = Math, read = () => typeof Math.abs(-1);
    log("number");
    register(() => log(read()));
    if (flag) Math = { abs: () => false };
    log(read(), initial.abs(-1));
    "#);
}
