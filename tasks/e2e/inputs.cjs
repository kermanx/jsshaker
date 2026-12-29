const assert = require("node:assert/strict");
const { test } = require("node:test");
const { runInNewContext } = require("node:vm");
const { shakeSingleModule: single, shakeMultiModule: graph } = require(process.argv[2] || "jsshaker");

function failure(run) {
  try {
    run();
  } catch (error) {
    return error.message.replaceAll("\\", "/");
  }
  assert.fail("expected the input to be rejected");
}

test("input errors do not return a partial graph or terminate the host", () => {
  assert.deepEqual([
    failure(() => single("const x = ;", {})),
    failure(() => single("let n; let n;", { preset: "disabled" })),
    failure(() => graph({}, "missing.mjs", {})),
    failure(() => graph({ "e.js": 'import "./x"' }, "e.js", {})),
    failure(() => graph({ "e.js": "", "./e.js": "f()" }, "e.js", {})),
  ], [
    "[/entry.js:1:11] Unexpected token",
    "[/entry.js:1:5] Identifier `n` has already been declared",
    '[missing.mjs] Module path "missing.mjs" was not found',
    'Cannot resolve module "./x" from "e.js"',
    'Duplicate module path "e.js"',
  ]);

  const { output } = graph({ "./e.js": 'import "./sub/../dep"', "./dep.mjs": "f()" }, "./e.js", {});
  assert.equal(output["dep.mjs"].code, "f();\n");
});

test("invalid options are recoverable", () => {
  const names = ["preset", "jsx", "constantFolding", "propertyMangling", "sourceType"];
  assert.deepEqual(names.map(name => failure(() => single("", { [name]: "bad" }))), [
    'Invalid tree shake option "bad"',
    'Invalid JSX preset "bad"',
    'Invalid constant_folding option "bad"',
    'Invalid property_mangling option "bad"',
    'Invalid source type "bad"',
  ]);
});

test("script grammar and source maps apply with optimization disabled", () => {
  const source = "var await=1; f(await)";
  const { output } = single(source, { sourceType: "script", sourceMap: true, preset: "disabled" });
  const map = JSON.parse(output.sourceMapJson);
  assert.deepEqual([output.code, map.sourcesContent, map.mappings.length > 0], [
    "var await = 1;\nf(await);\n", [source], true,
  ]);
});

test("module output keys are stable across calls and source registration order", () => {
  const entry = ["entry.mjs", 'import "./b.mjs"; import "./a.mjs";'];
  const a = ["a.mjs", "first()"];
  const b = ["b.mjs", "second()"];
  const files = [entry, a, b];
  const keys = sources => Object.keys(graph(Object.fromEntries(sources), "entry.mjs", { advanced: true }).output);
  const initial = keys(files);
  assert.deepEqual(initial, ["a.mjs", "b.mjs", "entry.mjs"]);
  assert.deepEqual(keys(files), initial);
  assert.deepEqual(keys(files.reverse()), initial);
  assert.deepEqual(keys([["entry.mjs", 'import("./lazy")'], ["lazy.js", "load()"], a]), [
    "entry.mjs", "lazy.js",
  ]);
});

test("minification preserves unused reads that can throw", () => {
  const { output } = single("function f() { Thing; class Thing {} } f()", { advanced: true, minify: true });
  assert.equal(output.code, "function f(){Thing;class Thing{}}f();");
});

test("minification shortens locals while keeping script globals and callable names", () => {
  const source = `
    var scriptGlobal = 7;
    function read(veryLongLocalBinding) {
      function inner() {}
      return [veryLongLocalBinding, inner.name, (class Example {}).name, globalThis.scriptGlobal].join("/");
    }
    read(23);
  `;
  const { output } = single(source, { sourceType: "script", sourceMap: true, minify: true });
  assert.equal(runInNewContext(output.code), "23/inner/Example/7");
  assert.doesNotMatch(output.code, /veryLongLocalBinding/);
  assert.deepEqual(JSON.parse(output.sourceMapJson).names, ["veryLongLocalBinding"]);
});

test("minification keeps legal notices and bundler annotations", () => {
  const source = `/*! @license keep */
    /** API docs */
    // implementation
    export const load = () => import(/* @vite-ignore */ "./chunk.js");`;
  assert.equal(single(source, { minify: true }).output.code,
    "/*! @license keep */\nexport const load=()=>import(\n/* @vite-ignore */\n`./chunk.js`);");
  assert.deepEqual(single(source, {}).output.code.split("\n").slice(0, 3),
    ["/*! @license keep */", "/** API docs */", "// implementation"]);
});

test("JSX component bindings stay distinct from intrinsic tags and free names", () => {
  const { output } = single(`
    export function render({ Icon }, kit, on) {
      const Tag = on ? Icon : kit.Fallback;
      return <Tag owner={Tag} other={_e}><kit.Child /><Icon /></Tag>;
    }
  `, { jsx: "react", minify: true, advanced: true });
  assert.equal(output.code,
    "export function render({Icon:__e},t,n){const _r=n?__e:t.Fallback;return<_r owner={_r} other={_e}><t.Child/><__e/></_r>}");
});

test("minification keeps names inferred from parameter defaults", () => {
  const { output } = single(`
    function read(handler = () => 1, { e = class {} } = {}, veryLongParameter) {
      return [handler.name, e.name, veryLongParameter, (() => handler.name)()].join("/");
    }
    read(void 0, {}, 7);
  `, { minify: true });
  assert.equal(output.code,
    "function read(handler=()=>1,{e=class{}}={},r){return[handler.name,e.name,r,(()=>handler.name)()].join(`/`)}read(void 0,{},7);");
  assert.equal(runInNewContext(output.code), "handler/e/7/handler");
});

test("catch keys and defaults keep access to outer bindings after minification", () => {
  const { output } = single(`
    function read(key, outer) {
      try { throw {a: 1} } catch ({[key]: found, x: get = () => outer}) {
        let outer = 4;
        return [found, get(), outer].join("/");
      }
    }
    read("a", 2);
  `, { minify: true });
  assert.equal(output.code,
    "function read(t,n){try{throw{a:1}}catch({[t]:r,x:get=()=>n}){let i=4;return[r,get(),i].join(`/`)}}read(`a`,2);");
  assert.equal(runInNewContext(output.code), "1/2/4");

  const array = single(`
    function read(value) {
      try { throw [0] } catch ([item, fallback = value, first = item]) { return fallback + "/" + first }
    }
    read(8);
  `, { minify: true });
  assert.equal(runInNewContext(array.output.code), "8/0");
});

test("a cache hit keeps renamed property keys aligned with the receiver", () => {
  const { output, stat } = single(`
    function read() { return { A: "alpha", B: "bravo" }[this] }
    emit(read.call(a ? "A" : "B"), read.call(b ? "B" : "A"));
  `, { advanced: true, enableFnStats: true });
  const run = new Function("a", "b", "emit", '"use strict";' + output.code);
  const calls = [];
  for (const flag of [true, false]) run(flag, flag, (...values) => calls.push(values));
  assert.deepEqual([stat.fnCache.cacheHits, calls], [1, [["alpha", "bravo"], ["bravo", "alpha"]]]);
});

test("a branching call graph keeps the ordered effects of fresh arguments", () => {
  const layers = Array.from({ length: 14 }, (_, i) =>
    `function f${i + 1}(x) { f${i}({n:x.n*2}); f${i}({n:x.n*2+1}) }`
  );
  const { output, diagnostics } = single(`
    function f0(x, cache) { if (cache) unexpected(); visit(x.n) }
    ${layers.join("\n")}
    f14({n:0});
  `, { advanced: true, minify: true });
  let visits = 0;
  runInNewContext(output.code, { visit: n => assert.equal(n, visits++) });
  assert.deepEqual([diagnostics, visits, output.code.includes("unexpected")], [[], 16384, false]);
});

test("escaping callbacks cannot reset the recursion limit at every step", () => {
  // Each escaping closure re-enters the same dispatch and invoke pair.
  const steps = Array.from({ length: 45 }, (_, i) =>
    `function step${i}() { dispatch(() => later(() => step${i + 1}())) }`
  );
  const { output, diagnostics } = single(`
    function invoke(cb) { cb() }
    function dispatch(cb) { invoke(cb) }
    ${steps.join("\n")}
    function step45() { done() }
    step0();
  `, { advanced: true, minify: true });
  const pending = [];
  let finishes = 0;
  runInNewContext(output.code, { later: fn => pending.push(fn), done: () => finishes++ });
  for (const fn of pending) fn();
  assert.deepEqual([diagnostics, pending.length, finishes], [[], 45, 1]);
});

test("widening a recursive call still permits later callers to pass more arguments", () => {
  const { output } = single(`
    function render(n, emit, cache) {
      if (n) render(n - 1, emit);
      else emit(cache);
    }
    render(2, log);
    render(0, log, 42);
  `, { advanced: true, minify: true });
  const seen = [];
  runInNewContext(output.code, { log: value => seen.push(value) });
  assert.deepEqual(seen, [undefined, 42]);
});
