use insta::assert_snapshot;
use jsshaker::{FnStats, JsShakerOptions, TreeShakeConfig, tree_shake, vfs::SingleFileFs};
use oxc::span::GetSpan;

fn shake(source: &str, advanced: bool, enable_fn_cache: bool) -> (String, FnStats) {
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
  (code.clone(), result.fn_stats.unwrap())
}

#[test]
fn function_declaration_spans_survive_tree_shake() {
  let source = "function run() {} const fn = () => 1; class Box {}";
  let (_, stats) = shake(source, true, true);
  // The AST arena has been dropped by the time callers inspect these spans.
  let mut declarations: Vec<_> = stats
    .overall
    .function_declarations
    .iter()
    .map(|declaration| declaration.span().source_text(source))
    .collect();
  declarations.sort_unstable();
  assert_snapshot!(declarations.join("\n"), @"() => 1\nclass Box {}\nfunction run() {}");
}

fn cached(source: &str) -> String {
  assert_eq!(shake(source, false, true).0, shake(source, false, false).0, "{source}");
  let (code, stats) = shake(source, true, true);
  assert_eq!(code, shake(source, true, false).0, "{source}");
  format!("hits: {}\n{code}", stats.overall.cache_hits)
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
fn using_a_loop_value_does_not_publish_later_stores() {
  let run = |callbacks: &str| {
    let source = format!(
      "let active=true; function set(v) {{ active=v }}
       function run(next) {{
         if (active) {{ let w=0; while(next()) if (w<next()) w++; return w /= 2 }}
       }}
       expose({callbacks})"
    );
    let (code, _) = shake(&source, true, true);
    code.split_once("expose(").unwrap().0.trim().to_owned()
  };
  let code = run("run,set");
  assert_eq!(code, run("set,run"));
  assert_snapshot!(code, @r#"
let active = true;
function set(v) {
	active = v;
}
function run(next) {
	if (active) {
		let w = 0;
		while (next()) if (w < next()) w++;
		return w / 2;
	}
}
"#);
}

#[test]
fn an_escaped_setter_can_write_after_a_definite_store() {
  assert_snapshot!(cached(
    "function run(next) {
       let x=0; while(next()) x=next();
       expose(v=>x=v); x=456; return ()=>x
     }
     expose(run)"
  ), @r#"
hits: 0
function run(next) {
	let x = 0;
	while (next()) x = next();
	expose((v) => x = v);
	x = 456;
	return () => x;
}
expose(run);
"#);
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
fn dead_compound_store_keeps_coercion_and_shared_operands() {
  assert_snapshot!(cached(
    "function f(x){ log(0); x/=2 }
     f(1); f({valueOf(){ log(1); return 2 }})"
  ), @r#"
hits: 0
function f(x) {
	log(0);
	x / 2;
}
f(1);
f({ valueOf() {
	log(1);
	return 2;
} });
"#);
}

#[test]
fn unused_updates_still_convert_the_original_value() {
  let source = "let value={valueOf(){log(1);return 2}}; value++";
  let (code, _) = shake(source, true, true);
  assert_eq!(code, shake(source, false, true).0);
  assert_snapshot!(code, @r#"
let value = { valueOf() {
	log(1);
	return 2;
} };
value++;
"#);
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
fn unions_do_not_prove_runtime_identity() {
  assert_snapshot!(cached(
    "const pick=x=>x?1:2; log(pick(a)===pick(b), Object.is(pick(a),pick(b)))"
  ), @r#"
    hits: 3
    const pick = (x) => x ? 1 : 2;
    log(pick(a) === pick(b), Object.is(pick(a), pick(b)));
    "#);
  assert_snapshot!(cached("const v=flag?0:NaN; log(v===v)"), @r#"
    hits: 0
    const v = flag ? 0 : NaN;
    log(v === v);
    "#);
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
console.log((a, 1), (b, 1), size(c ? "A" : "CC"));"#);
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

fn visit_tree(depth: usize, deferred: bool) -> String {
  let mut source = String::from("function visit0(item) { report(item.value) }");
  for i in 0..depth {
    let calls = (0..4).map(|n| format!("visit{i}({{value:item.value+{n}}});")).collect::<String>();
    let body = if deferred { format!("publish(() => {{ {calls} }})") } else { calls };
    source.push_str(&format!("function visit{}(item) {{ {body} }}", i + 1));
  }
  source
}

#[test]
fn replay_revisits_local_reads_even_after_the_array_escapes() {
  let source = "function invoke(cb){cb()} publish(invoke);
    let enabled=false;
    function run(){
      const a=[]; invoke(()=>{if(enabled)a.push(42)});
      if(a.length) log(1);
      for(const v of a) log(v);
      keep(a);
    }
    publish(()=>run()); enabled=true;";
  let code = shake(source, true, true).0;
  assert_eq!(code, shake(source, true, false).0);
  let body = code.split_once("function run() {").unwrap().1;
  assert_snapshot!(body.split_once("keep(a)").unwrap().0.trim(), @r#"
const a = [];
	invoke(() => {
		if (enabled) a.push(42);
	});
	if (a.length) log(1);
	for (const v of a) log(v);
"#);
}

#[test]
fn replay_keeps_the_string_and_recursive_result_returned_after_for_each() {
  let source = r#"let ready=false;
    function visit(nodes){
      let tail="",branch=[];
      nodes.forEach(n=>{if(ready){tail+=n.id;branch=[n,...visit(n.children)]}});
      return [tail,branch]
    }
    publish(visit); ready=true;"#;
  let code = shake(source, true, true).0;
  assert_eq!(code, shake(source, true, false).0);
  let body = code.split_once("if (ready) {").unwrap().1;
  assert_snapshot!(body.split_once("publish(visit)").unwrap().0.trim(), @r#"
tail += n.id;
			branch = [n, ...visit(n.children)];
		}
	});
	return [tail, branch];
}
"#);
}

#[test]
fn a_deferred_field_only_exposes_the_reads_after_its_write() {
  let report = |before: &str| {
    let source = format!(
      "let enabled=false; const slot={{}};
       function use(){{if(enabled)poke(slot.v)}} publish(use);
       function run(){{const obj={{}}; {before} use();report(obj.x||0);slot.v=obj}}
       publish(run);enabled=true;"
    );
    let code = shake(&source, true, true).0;
    assert_eq!(code, shake(&source, true, false).0);
    code.lines().find(|line| line.contains("report(")).unwrap().trim().to_owned()
  };
  assert_snapshot!(report(""), @"report(0);");
  // Storing the same object again cannot erase the earlier exposure.
  assert_snapshot!(report("slot.v=obj;"), @"report(obj.x || 0);");
  assert_snapshot!(report("probe(obj.x);slot.v=obj;"), @"report(obj.x || 0);");
}

#[test]
fn reentrant_publication_keeps_the_call_that_reached_the_cutoff() {
  let run = |step: &str, leaf: &str, entry: &str| {
    let source = format!(
      "let enabled=false;
       function before(){{if(enabled)publish(helper)}} publish(before);
       function helper(n,x){{if(n){{if(n===1)enabled=true;{step}}}else {leaf}}}
       {entry}"
    );
    let code = shake(&source, true, true).0;
    assert_eq!(code, shake(&source, true, false).0);
    code.lines().last().unwrap().to_owned()
  };
  assert_snapshot!(run("helper(n-1,x)", "report(x)", "helper(2,42)"), @"helper(2, 42);");
  assert_snapshot!(
    run("new helper(n-1,x)", "x()", "new helper(2,()=>report(42))"),
    @"new helper(2, () => report(42));"
  );
}

#[test]
fn a_replayed_helper_can_first_use_its_mutable_inputs_after_the_caller_returns() {
  // Enter the summary retry before analyzing the published callback.
  let source = visit_tree(12, false)
    + r#"queue(()=>visit12({value:source}));
       let enabled=false;
       function run(items) {
         const out=[]; for(const item of items) append(out,item);
         for(const value of out) log(value);
         const box={done:false}; mark(box); if(box.done) log("box");
         let seen=false; invoke(()=>seen=true); if(seen) log("closure");
         let changed=false;
         notify.call({activate(){changed=true}}); if(changed) log("method");
       }
       function append(out,item){if(enabled)out.push(item)}
       function mark(obj){if(enabled)obj.done=true}
       function invoke(cb){if(enabled)cb()}
       function notify(){if(enabled)this.activate()}
       publish(run);enabled=true;"#;
  let (code, _) = shake(&source, true, true);
  let body = code.split_once("function run(items) {").unwrap().1;
  let body = body.split_once("function append").unwrap().0;
  assert_snapshot!(body.trim(), @r#"
const out = [];
	for (const item of items) append(out, item);
	for (const value of out) log(value);
	const box = { done: false };
	mark(box);
	if (box.done) log("box");
	let seen = false;
	invoke(() => seen = true);
	if (seen) log("closure");
	let changed = false;
	notify.call({ a() {
		changed = true;
	} });
	if (changed) log("method");
}
"#);
}

#[test]
fn a_hot_helper_can_first_mutate_an_indirect_input_on_replay() {
  // Only the ninth call reads enabled. The first eight short circuit
  // before reading it, so their caller has no direct dependency on it.
  let code = shake(
    "let enabled=false;
     function body(i){const a=[]; fill(i,[a][index]); for(const x of a) log(x)}
     function fill(i,a){if(i===8&&enabled)a.push(42)}
     function run(){
       function f(i){body(i)}
       function g(i){log(i);f(i)}
       g(0);g(1);g(2);g(3);g(4);g(5);g(6);g(7);g(8)
     }
     publish(run);enabled=true;",
    true,
    true,
  )
  .0;
  let body = code.split_once("function body(i) {").unwrap().1;
  assert_snapshot!(body.split_once("function fill").unwrap().0.trim(), @r#"
const a = [];
	fill(i, [a][index]);
	for (const x of a) log(x);
}
"#);
}

#[test]
fn nested_registrations_share_the_outer_specialization_budget() {
  // Restarting specialization at each registration expands to 4^8 visits.
  let source = visit_tree(8, true) + "visit8({value: tree})";
  let (code, _) = shake(&source, true, true);
  let leaf = code.lines().find(|line| line.contains("report(")).unwrap();
  assert_snapshot!(leaf.trim(), @"report(item.value);");
}

#[test]
fn a_write_replays_all_subscribers_without_rebuilding_the_same_tree() {
  let mut source = visit_tree(6, false);
  source
    .push_str("let active=false; function listen(id){queue(()=>{if(active) visit6({value:id})})}");
  for id in 0..10 {
    source.push_str(&format!("listen({id});"));
  }
  source.push_str("active=enabled;");
  let (code, _) = shake(&source, true, true);
  let guard = code.lines().find(|line| line.contains("if (active)")).unwrap();
  let ids: Vec<_> =
    code.lines().filter_map(|line| line.strip_prefix("listen(")?.strip_suffix(");")).collect();
  assert_snapshot!(format!("{}\n{}", guard.trim(), ids.join(",")), @"
  if (active) visit6({ value: id });
  0,1,2,3,4,5,6,7,8,9
  ");
}

#[test]
fn publishing_an_existing_callback_preserves_its_specializations() {
  let (code, _) = shake(
    "function read(item) { if(item.debug) trace(); log(item.id) }
     function visit(x) { read(x) }
     function forward(x) { visit(x) }
     function send(batch) { for(const id of [1,2,3,4,5]) forward({id, batch}) }
     function later() { send(2) }
     publish(() => { send(1); publish(later) })",
    true,
    true,
  );
  let reader = code.split_once("function visit").unwrap().0;
  assert_snapshot!(reader.trim(), @"function read(item) {
	log(item.a);
}");
}

#[test]
fn a_replayed_subscription_can_publish_its_own_successor() {
  let (code, _) = shake(
    "function start(row) {
       function watch() {
         let ready = false;
         read(() => ready && start({value: row.value + 1}));
         write(() => ready = true);
       }
       watch();
       log(row.value);
     }
     start({value: 1})",
    true,
    true,
  );
  assert_snapshot!(code, @r#"
function start(row) {
	function watch() {
		let ready = false;
		read(() => ready && start({ value: row.value + 1 }));
		write(() => ready = true);
	}
	watch();
	log(row.value);
}
start({ value: 1 });
"#);
}

#[test]
fn mutual_replays_keep_both_edges() {
  let (code, _) = shake(
    "function tick(x) { let a = false; on(() => a && tock({})); set(() => a = true); log(x) }
     function tock(y) { let b = false; on(() => b && tick({})); set(() => b = true); log(y) }
     tick({})",
    true,
    true,
  );
  let edges =
    code.lines().map(str::trim).filter(|line| line.starts_with("on(")).collect::<Vec<_>>();
  assert_snapshot!(edges.join("\n"), @r#"
on(() => a && tock({}));
on(() => b && tick({}));
"#);
}

#[test]
fn async_replay_reenters_the_enclosing_task() {
  let (code, _) = shake(
    "async function step() {
       let live = false;
       async function next() { if (live) step({}) }
       next();
       live = ready;
     }
     step({})",
    true,
    true,
  );
  assert_snapshot!(code, @r#"
async function step() {
	let live = false;
	async function next() {
		if (live) step();
	}
	next();
	live = ready;
}
step();
"#);
}

#[test]
fn unrelated_subscribers_do_not_widen_a_replayed_call() {
  let reader = |extra: &str| {
    let source = format!(
      "function read(item) {{ return item.id }}
       let ready = false;
       queue(() => {{ if(ready) log(read({{id: 42}})) }});
       {extra} ready = enabled;"
    );
    let (code, _) = shake(&source, true, true);
    code.lines().find(|line| line.contains("log(")).unwrap().trim().to_owned()
  };
  let alone = reader("");
  assert_eq!(alone, reader("for (const i of [1,2,3,4,5,6,7,8]) queue(() => {if(ready) ping(i)});"));
  assert_snapshot!(alone, @"if (ready) log(42);");
}

#[test]
fn forwarded_defaults_survive_call_site_widening() {
  let helpers = |extra: &str| {
    let source = format!(
      "function emit(i, after=()=>{{}}) {{ log(i); after() }}
       function forward(i, cb) {{ emit(i, cb) }}
       function run() {{
         for (const i of [1,2,3,4,5,6,7,8,9]) forward(i);
         {extra}
       }}
       run()"
    );
    let (code, _) = shake(&source, true, true);
    code.split_once("function run").unwrap().0.trim().to_owned()
  };
  assert_snapshot!(helpers(""), @"function emit(i) {
	log(i);
}
function forward(i) {
	emit(i);
}");
  assert_snapshot!(helpers("forward(10, done)"), @"function emit(i, after = () => {}) {
	log(i);
	after();
}
function forward(i, cb) {
	emit(i, cb);
}");
}

#[test]
fn callback_specializations_are_independent_of_cache_warmup() {
  let compile = |order: &str| {
    let source = format!(
      "function inc(x) {{ return x + 1 }}
       function once() {{ log(inc(1)) }}
       function batch() {{ for (const i of [1,2,3,4,5,6,7,8,9]) log(inc(i)) }}
       {order}"
    );
    let (code, _) = shake(&source, true, true);
    code.split_once("publish(").unwrap().0.to_owned()
  };
  let cold = compile("publish(batch); publish(once)");
  assert_eq!(cold, compile("publish(once); publish(batch)"));
  let once = cold.lines().find(|line| line.contains("log(")).unwrap();
  assert_snapshot!(once.trim(), @"log(2);");
}

#[test]
fn repeated_array_arguments_keep_only_their_entry_shape() {
  let reader = |argument: &str| {
    let source = format!(
      "function read(pair) {{ log(pair.length, pair[0]) }}
       function batch(rest) {{
         for (const id of [1,2,3,4,5,6,7,8,9]) read({argument})
       }}
       publish(batch)"
    );
    let (code, _) = shake(&source, true, true);
    assert_eq!(code, shake(&source, true, false).0);
    code.lines().find(|s| s.contains("log(")).unwrap().trim().to_owned()
  };
  assert_snapshot!(reader("[id, 0]"), @"log(2, pair[0]);");
  assert_snapshot!(reader("[id, ...rest]"), @"log(pair.length, pair[0]);");
}

#[test]
fn repeated_async_calls_share_the_nested_work() {
  let batch = |ids: &str| {
    let source = format!(
      "async function store(k, v) {{ await tick(); log(k, v) }}
       async function send(pair) {{ if (pair.length !== 2) fail(); await store(pair[0], pair[1]) }}
       async function batch() {{ for (const id of [{ids}]) await send([id, side(id)]) }}
       publish(batch)"
    );
    let (code, stats) = shake(&source, true, true);
    let methods = code.split_once("async function batch").unwrap().0.trim();
    (methods.to_owned(), stats.overall.total_calls)
  };
  let (_, once) = batch("1");
  let (methods, calls) = batch("1,2,3,4,5,6,7,8,9");
  assert!(calls <= once + 8, "{calls} calls for nine inputs, {once} for one");
  assert_snapshot!(methods, @"async function store(k, v) {
	await tick();
	log(k, v);
}
async function send(pair) {
	await store(pair[0], pair[1]);
}");
}

#[test]
fn repeated_calls_are_independent_of_sibling_cache_hits() {
  let compile = |read: &str, task: &str, callbacks: &str| {
    let source = format!(
      "function read(item) {{ if (item.debug) fail(); log(item.id) }}
       function draw(x) {{ for (const id of [1,2,3,4,5]) {read}({{id:id+x}}) }}
       {task}
       expose({callbacks})"
    );
    let (code, _) = shake(&source, true, true);
    code.split_once("function draw").unwrap().0.trim().to_owned()
  };
  let reader = |task: &str, callbacks: &str| compile("read", task, callbacks);
  let dispatch = |run: &str| {
    format!("function skip() {{}} {run} function batch(x) {{ for (const n of [0,x]) run(n) }}")
  };
  let task = dispatch("async function run(x) { await (flag ? draw : skip)(x) }");
  let arrow = dispatch("const run = async x => { await (flag ? draw : skip)(x) };");
  let loops = "function loop(next) { for (let x=0; next(); x=next()) draw(x) }
               function later(next) { while (next()) expose(loop) }
               function* list(next) { for (let x=0; next(); x=next()) { draw(x); yield x } }";
  let mixed = "function batch(x) { for (const n of [x,0]) draw(n) }";
  let captured = "function relay(a,b) { function outer(y) { draw(b) } outer(a) }
                  function batch(x) { for (const [a,b] of [[0,x],[x,0]]) relay(a,b) }";
  let cold = reader("", "x => draw(x)");
  for (body, callback) in [
    (task.as_str(), "batch"),
    (arrow.as_str(), "batch"),
    (loops, "later"),
    (loops, "next => list(next)"),
    (mixed, "batch"),
    (
      "function forward(x) { draw(x) } function bridge(x) { forward(x) }
      function batch(x) { bridge(0); bridge(x) }",
      "batch",
    ),
    (captured, "batch"),
  ] {
    assert_eq!(cold, reader(body, &format!("{callback}, x => draw(x)")), "{callback}");
    assert_eq!(cold, reader(body, &format!("x => draw(x), {callback}")), "{callback}");
  }
  // With 64 forwarders the distinguishing caller first falls outside a u64.
  let deep = (0..64).fold("read".to_owned(), |f, _| format!("(i => {f}(i))"));
  assert_eq!(cold, compile(&deep, mixed, "batch, x => draw(x)"));
  assert_eq!(cold, compile(&deep, mixed, "x => draw(x), batch"));
  assert_snapshot!(cold, @"function read(item) {
	log(item.a);
}");
  // Two concrete calls through the same site still share one budget.
  let local = "function batch() { for (const n of [0,1]) draw(n) }";
  assert_snapshot!(reader(local, "batch"), @"function read(item) {
	if (item.debug) fail();
	log(item.id);
}");
}

#[test]
fn hot_calls_only_keep_observed_instance_fields() {
  let grid = |fill: &str| {
    // The ninth call reaches the same site through two common callers.
    let calls = (0..9).map(|i| format!("block({i});")).collect::<String>();
    let source = format!(
      "class Grid {{
         constructor(x) {{ this.used=x; this.extra=9 }}
         set(v,d) {{ this.used=v+d }}
       }}
       function run() {{
         function fill(n) {{ {fill} }}
         function row(n) {{ fill(n) }}
         function block(n) {{ row(n) }}
         {calls}
       }}
       publish(run)"
    );
    let (code, _) = shake(&source, true, true);
    code.split_once("function run").unwrap().0.trim().to_owned()
  };
  assert_snapshot!(grid("const g=new Grid(n);log(g.used)"), @"class Grid {
	constructor(x) {
		this.a = x;
	}
}");
  let update = |ops| grid(&format!("const g=new Grid(0);{ops};log(g.used)"));
  let first = update("g.set(n,1);g.set(n,2)");
  assert_eq!(first, update("g.set(n,2);g.set(n,1)"));
  assert_snapshot!(first, @"class Grid {
	constructor(x) {
		this.a = 0;
	}
	b(v, d) {
		this.a = v + d;
	}
}");
}

#[test]
fn nested_allocations_still_share_the_callers_budget() {
  let mut source = "class T0 { constructor(x) { this.value=x } }".to_owned();
  for i in 0..10 {
    source.push_str(&format!(
      "class T{} {{ constructor(x) {{
          this.value=new T{i}(x).value + new T{i}(x+1).value
       }} }}",
      i + 1
    ));
  }
  source.push_str("publish(() => log(new T10(1).value))");
  let (_, stats) = shake(&source, true, true);
  // A full expansion would reach 1,024 leaves alone.
  let calls = stats.overall.total_calls;
  assert!(calls < 1024, "expanded the entire constructor tree ({calls} calls)");
}

#[test]
fn cached_wrapper_observes_nested_recursion_limit() {
  let compile = |callbacks: &str| {
    let source = format!(
      "const leaf = function label(x) {{ return x + 1 }};
       function invoke(fn, x) {{ return fn(x) }}
       function shallow(x) {{ return invoke(leaf, x) }}
       function middle(x) {{ return invoke(shallow, x) }}
       expose({callbacks})"
    );
    let (code, _) = shake(&source, true, true);
    code.split_once("expose(").unwrap().0.to_owned()
  };
  let warm = compile("x => middle(x), x => invoke(middle, x)");
  assert_eq!(warm, compile("x => invoke(middle, x), x => middle(x)"));
  let leaf = warm.split_once("function invoke").unwrap().0;
  assert_snapshot!(leaf.trim(), @"const leaf = function label(x) {
	return x + 1;
};");
}

#[test]
fn retry_does_not_invalidate_every_prototype_reader_again() {
  let mut source = visit_tree(6, false);
  source.push_str(
    "function listen(id){queue(()=>{report(()=>id); if(({}).active) visit6({value:id})})}",
  );
  for id in 0..10 {
    source.push_str(&format!("listen({id});"));
  }
  source.push_str("install(external.__proto__);");
  let (code, stats) = shake(&source, true, true);
  let guard = code.lines().find(|line| line.contains(".active")).unwrap();
  // Seven visit helpers, one listener factory and two closures per subscriber.
  // Replaying the inherited read allocates the reported closure a second time.
  let instances = stats.overall.function_instances;
  assert_snapshot!(format!("{instances} functions\n{}", guard.trim()), @"
  28 functions
  if ({}.active) visit6({ value: id });
  ");
}

#[test]
fn published_throws_do_not_interrupt_the_publisher() {
  let setup = |read: &str| {
    let source = format!(
      "let state = 0;
       function setup() {{ register(() => {{ {read} throw 1 }}); state = 1; }}
       setup(); log(state);"
    );
    let (code, _) = shake(&source, true, true);
    assert_eq!(code, shake(&source, true, false).0);
    code
  };
  assert_snapshot!(setup(""), @"function setup() {
	register(() => {
		throw 1;
	});
}
setup();
log(1);");
  // The host may run the callback before or after the assignment.
  assert_snapshot!(setup("log(state);"), @"let state = 0;
function setup() {
	register(() => {
		log(state);
		throw 1;
	});
	state = 1;
}
setup();
log(state);");
}

#[test]
fn replayed_throws_do_not_interrupt_the_writer() {
  let update = |body, callbacks| {
    let source = format!(
      "let ready;
       const listen = () => {{ if (ready) {{ {body} }} }};
       const update = () => {{
         let x = 0;
         true && (ready = true, ping(), x = 1);
         if (!x) dead()
       }};
       publish({callbacks})"
    );
    let (code, _) = shake(&source, true, true);
    let before_publish = code.split_once("publish(").unwrap().0;
    before_publish.split_once("const update = ").unwrap().1.trim().to_owned()
  };
  let expected = update("throw 1", "listen, update");
  assert_eq!(expected, update("throw 1", "update, listen"));
  assert_eq!(expected, update("try { throw 1 } finally { cleanup() }", "listen, update"));
  assert_snapshot!(expected, @"() => {
	ready = true, ping();
};");
}

#[test]
fn throwing_calls_exit_each_caller() {
  assert_snapshot!(cached(
    "function stop(){throw 1} const run=()=>stop();
     try{run()}catch{} try{run();unreachable()}finally{cleanup()}"
  ), @r#"hits: 0
function stop() {
	throw 1;
}
const run = () => stop();
try {
	run();
} finally {
	cleanup();
}"#);
  assert_snapshot!(cached(
    "function read(){null.value}
     function safe(){try{read()}catch{log()}}
     safe(); safe(); try{read();unreachable()}catch{}"
  ), @r#"hits: 1
function read() {
	null.value;
}
function safe() {
	try {
		read();
	} catch {
		log();
	}
}
safe();
safe();
try {
	read();
} catch {}"#);
}

#[test]
fn recursive_dispatch_preserves_the_same_guard_in_both_orders() {
  let compile = |export: &str| {
    let source = format!("{}{export}", include_str!("fixtures/recursive_dispatch.js"));
    let swapped = source.replace("left : right", "right : left");
    let (code, _) = shake(&source, true, true);
    let (other, _) = shake(&swapped, true, true);
    assert_eq!(code, other.replace("right : left", "left : right"));
    code
  };
  assert!(!compile("").contains("throw"));
  // A host can pass a non-callable even though walk always passes a function.
  let exposed = compile("export { map }");
  let guard = exposed.lines().find(|s| s.contains("throw")).unwrap().trim();
  assert_snapshot!(guard, @r#"if (typeof f !== "function") throw 0;"#);
}

#[test]
fn publishing_an_active_getter_preserves_sibling_calls() {
  let save = |value, callbacks| {
    let source = format!(
      "function save(o, flag=false) {{ log(o, !flag) }}
       class A {{ static get x() {{ return save(this, {value}) }} }}
       class B {{ static get x() {{ return save(this) }} constructor(s=A.x) {{ B.x }} }}
       class C {{ run(x) {{ new B(x) }} }}
       function run() {{ new C().run(0) }}
       function publish() {{ expose(new C()) }}
       expose({callbacks})"
    );
    let (code, _) = shake(&source, true, true);
    code.split_once("class A").unwrap().0.trim().to_owned()
  };
  let stable = |value| {
    let code = save(value, "run, publish");
    assert_eq!(code, save(value, "publish, run"));
    code
  };
  assert_snapshot!(stable("false"), @"function save(o) {\n\tlog(o, true);\n}");
  assert_snapshot!(stable("true"), @"function save(o, flag = false) {\n\tlog(o, !flag);\n}");
}

#[test]
fn nested_callback_publishes_a_suspended_constructor() {
  let slots = |pair, queued| {
    let source = format!(
      "class Box {{ constructor() {{
         this.callbacks = slots(() => {{ if (check(this.callbacks)) expose(this); return 1 }});
         this.callbacks[{queued}]()
       }} }}
       function slots(update) {{
         const a = () => update(), b = () => queue(() => update());
         return [{pair}]
       }}
       expose(() => new Box())"
    );
    let (code, _) = shake(&source, true, true);
    code.lines().find(|s| s.contains("queue(")).unwrap().trim().to_owned()
  };
  let direct_first = slots("a,b", 1);
  assert_eq!(direct_first, slots("b,a", 0));
  assert_snapshot!(direct_first, @"const a = () => (update(), 1), b = () => queue(() => (update(), 1));");
}

#[test]
fn widened_calls_only_drop_unused_literal_results() {
  let emit = |body: &str, callers: &str| {
    let source = format!("function emit(i) {{ {body} }} {callers}");
    let (code, _) = shake(&source, true, true);
    assert_eq!(code, shake(&source, true, false).0);
    code.split_once("function run").unwrap().0.trim().to_owned()
  };
  let body = "return sink(i), !0";
  let batch = |callbacks: &str| {
    emit(
      body,
      &format!(
        "function run(x) {{ for (const id of [1,2,3,4,5]) emit({{id:id+x}}) }}
       function batch(x) {{ for (const n of [0,x]) run(n) }}
       expose({callbacks})"
      ),
    )
  };
  let unused = batch("batch, x => run(x)");
  assert_eq!(unused, batch("x => run(x), batch"));
  assert_snapshot!(unused, @"function emit(i) {
	return sink(i);
}");
  // The ninth call built the summary but discarded its result.
  let run = |usage: &str| {
    format!(
      "function run() {{
       for (const i of [1,2,3,4,5,6,7,8,9,10]) {{ const ok = emit(i); {usage} }}
     }} run()"
    )
  };
  assert_snapshot!(emit(body, &run("if (i === 10) publish(ok)")), @"function emit(i) {
	return sink(i), true;
}");
  // A boolean result can require an observable conversion.
  assert_snapshot!(emit("sink(i); return i > 4", &run("")), @"function emit(i) {
	sink(i);
	return i > 4;
}");
}

#[test]
fn a_cached_global_probe_can_throw_after_the_host_changes() {
  assert_snapshot!(cached(
    "function probe() { Feature }
     probe(); removeFeature();
     try { probe() } catch (err) { report(err.name, typeof Feature) }"
  ), @r#"hits: 1
function probe() {
	Feature;
}
probe();
removeFeature();
try {
	probe();
} catch (err) {
	report(err.name, typeof Feature);
}"#);
}

#[test]
fn recursion_alone_does_not_expose_literal_results() {
  let visit = |calls: &str| {
    let source =
      format!("function visit(n) {{ if (n) visit(n-1); return trace(n), true; }} {calls}");
    let code = shake(&source, true, true).0;
    assert_eq!(code, shake(&source, true, false).0);
    code
  };
  assert_snapshot!(visit("visit(3)"), @"function visit(n) {
	if (n) visit(n - 1);
	return trace(n);
}
visit(3);");
  assert_snapshot!(visit("visit(3); publish(visit)"), @"function visit(n) {
	if (n) visit(n - 1);
	return trace(n), true;
}
visit(3);
publish(visit);");
}

#[test]
fn retry_flattens_a_recursive_family_without_losing_its_leaf() {
  // The fan-out makes the first pass exhaust its work budget. The retry
  // used to nest a function call and an exhaustive loop for each helper.
  let mut source = visit_tree(12, false)
    + "queue(()=>visit12({value:source}));
    function cycle(n){if(n)cycle(n-1);else f0(input)}";
  for i in 0..139 {
    source.push_str(&format!("function f{i}(n){{f{}(n)}}", i + 1));
  }
  source.push_str("function f139(n){if(n)f0(n-1);else report(7*6)} cycle(3)");
  let (code, _) = shake(&source, true, true);
  let leaf = code.split_once("function f139").unwrap().1;
  assert_snapshot!(leaf, @"(n) {
	if (n) f0(n - 1);
	else report(42);
}
cycle(3);");

  // Registering all the same functions together must not recursively
  // flush every pending sibling before the first one can return.
  let names = (0..140).map(|i| format!("f{i}")).collect::<Vec<_>>().join(",");
  let published = source.replace("cycle(3)", &format!("publish({names})"));
  let (code, _) = shake(&published, true, true);
  let leaf = code.lines().rfind(|line| line.contains("report(")).unwrap();
  assert_snapshot!(leaf.trim(), @"else report(42);");
}

#[test]
fn queued_siblings_publish_callbacks_and_replay_captured_reads() {
  let run = |order: &str| {
    let mut source = visit_tree(12, false)
      + "queue(()=>visit12({value:source}));
      let ready=false;
      function cycle(n){if(n)cycle(n-1);else {";
    source.push_str(order);
    source.push_str(
      "}}
       function read(){let value=0; write(x=>value=x); if(value) report(value);
         if(ready) report(1+2); send(1)}
       function write(cb){cb(42)}
       function set(){ready=true; send(2,7)}
       function send(x,k=3){log(x,k,arguments.length)}
       cycle(3)",
    );
    let (code, _) = shake(&source, true, true);
    code.split_once("function read").unwrap().1.to_owned()
  };
  let code = run("read();set()");
  assert_eq!(code, run("set();read()"));
  assert_snapshot!(code, @"() {
	let value = 0;
	write((x) => value = x);
	if (value) report(value);
	if (ready) report(3);
	send(1);
}
function write(cb) {
	cb(42);
}
function set() {
	ready = true;
	send(2, 7);
}
function send(x, k = 3) {
	log(x, k, arguments.length);
}
cycle(3);");
}

#[test]
fn replayed_writes_widen_repeated_local_reads_together() {
  let measure = |args: &str| {
    let source = format!(
      "function run() {{
         let ready=0, list=[], flag=0;
         publish(() => {{ if (ready) list.push(1) }});
         publish(() => {{ if (ready) flag=1 }});
         log({args});
         ready=1;
       }}
       publish(run)"
    );
    let (code, stats) = shake(&source, true, true);
    (code, stats.overall.total_calls)
  };
  let (code, calls) = measure("list.length, list.length, flag, flag");
  assert_eq!(calls, measure("list.length, flag").1);
  let reads = code.lines().find(|line| line.contains("log(")).unwrap();
  assert_snapshot!(reads.trim(), @"log(list.length, list.length, flag, flag);");
}

#[test]
fn widening_a_local_does_not_reach_captures_or_siblings() {
  let (code, _) = shake(
    "const shared = [4,5];
     function read(items) { return items.length }
     publish(() => {
       let ready=0, list=[];
       publish(() => { if (ready) list.push(1) });
       log(read(list), read(shared));
       ready=1;
     });
     publish(() => { log(read([1,2,3])) })",
    true,
    true,
  );
  let calls = code.lines().map(str::trim).filter(|line| line.starts_with("log("));
  assert_snapshot!(calls.collect::<Vec<_>>().join("\n"), @"
  log(read(list), 2);
  log(3);
  ");
}

#[test]
fn published_siblings_do_not_nest_their_entire_call_chain() {
  let mut source = String::from("function read(o){return o.x + 1} publish(()=>log(read({x:2})));");
  for i in 0..140 {
    source
      .push_str(&format!("function f{i}(n){{if(n)return f{}(n-1);return {i}+1}}", (i + 1) % 140));
  }
  let mut names = (0..140).map(|i| format!("f{i}")).collect::<Vec<_>>();
  let bodies = |names: &[String]| {
    let (code, _) = shake(&format!("{source}publish([{}])", names.join(",")), true, true);
    code.rsplit_once("publish(").unwrap().0.to_owned()
  };
  let code = bodies(&names);
  names.reverse();
  assert_eq!(code, bodies(&names));
  let (prefix, rest) = code.split_once("function f0(").unwrap();
  let leaf = rest.split_once("function f139").unwrap().1;
  assert_snapshot!(format!("{prefix}function f139{leaf}"), @"publish(() => log(3));
function f139(n) {
	if (n) return f0(n - 1);
	return 140;
}");
}

#[test]
fn a_pending_sibling_links_all_calls_before_a_callback_is_passed() {
  let (code, _) = shake(
    "function apply(value, cb){if (cb) cb(value); return value}
     function run(){
       let local = 0;
       log(apply(1), apply(2));
       apply(3, x => local = x);
       if (local) send(local);
     }
     publish(run, apply)",
    true,
    true,
  );
  assert_snapshot!(code, @"function apply(value, cb) {
	if (cb) cb(value);
	return value;
}
function run() {
	let local = 0;
	log(apply(1), apply(2));
	apply(3, (x) => local = x);
	if (local) send(local);
}
publish(run, apply);");
}

#[test]
fn a_single_entry_can_reach_a_long_chain_of_synchronous_writes() {
  let mut source = String::from(
    "function read(o){return o.x+1}
     function wrapper(o){return read(o)+1}
     function start(){let ok=false;f0(v=>ok=v);if(ok)log(wrapper({x:2}))}",
  );
  for i in 0..260 {
    source.push_str(&format!("const f{i} = done => f{}(done);", i + 1));
  }
  source.push_str("function f260(done){done(true)}publish(start)");
  let (code, _) = shake(&source, true, true);
  let (prefix, rest) = code.split_once("const f0").unwrap();
  let suffix = rest.split_once("function f260").unwrap().1;
  assert_snapshot!(format!("{prefix}function f260{suffix}"), @"function start() {
	let ok = false;
	f0((v) => ok = v);
	if (ok) log(4);
}
function f260(done) {
	done(true);
}
publish(start);");
}

#[test]
fn published_calls_preserve_the_same_inputs_at_both_ends_of_a_cycle() {
  let mut source = String::new();
  for i in 0..140 {
    source.push_str(&format!(
      "function f{i}(x){{if(next())return f{}(undefined);return {i}}}",
      (i + 1) % 140
    ));
  }
  let run = |order: &str| {
    let (code, _) = shake(&format!("{source}publish({order})"), true, true);
    code.rsplit_once("publish(").unwrap().0.to_owned()
  };
  let code = run("f0,f70");
  assert_eq!(code, run("f70,f0"));
  let edges: Vec<_> = code
    .lines()
    .filter(|line| line.contains("return f0(") || line.contains("return f70("))
    .map(str::trim)
    .collect();
  assert_snapshot!(edges.join("\n"), @"if (next()) return f70(void 0);
if (next()) return f0(void 0);");
}

#[test]
fn a_recursive_call_can_write_before_the_shared_body_reads_its_parameters() {
  let (code, _) = shake(
    "function visit(n, done, state) {
       let ready = false;
       const child = {};
       if(n) visit(n - 1, () => ready = true, child);
       if(ready) report(n);
       if(child.seen) report(child.seen);
       done();
       state.seen = n;
     }
     publish(visit)",
    true,
    true,
  );
  assert_snapshot!(code, @"function visit(n, done, state) {
	let ready = false;
	const child = {};
	if (n) visit(n - 1, () => ready = true, child);
	if (ready) report(n);
	if (child.seen) report(child.seen);
	done();
	state.seen = n;
}
publish(visit);");
}

#[test]
fn an_active_wrapper_replays_the_same_calls_in_both_publication_orders() {
  let mut source = String::from("function via(p){ p.fn(p.cb) }");
  for i in 0..6 {
    source.push_str(&format!(
      "function f{i}(done){{via({{fn:f{},cb:()=>report({i})}});if(done)done()}}",
      i + 1
    ));
  }
  source.push_str("function f6(done){if(done)done()}");
  let run = |order: &str| {
    let (code, _) = shake(&format!("{source}publish({order})"), true, true);
    code.rsplit_once("publish(").unwrap().0.to_owned()
  };
  // Partial publication used to specialize whichever entry ran first.
  let two = run("f0,f3");
  assert_eq!(two, run("f3,f0"));
  let f1 = &two[two.find("function f1").unwrap()..two.find("function f2").unwrap()];
  assert_snapshot!(f1, @"function f1(done) {
	via({
		fn: f2,
		cb: () => report(1)
	});
	if (done) done();
}");

  // With every sibling registered, calling through via must not charge
  // the suspended caller's recursion budget to the next entry.
  let all = run("f0,f1,f2,f3,f4,f5,f6");
  assert_eq!(all, run("f6,f5,f4,f3,f2,f1,f0"));
  assert_snapshot!(all.split_once("function f1").unwrap().0, @"function via(p) {
	p.a(p.cb);
}
function f0(done) {
	via({
		a: f1,
		cb: () => report(0)
	});
	if (done) done();
}");
}
