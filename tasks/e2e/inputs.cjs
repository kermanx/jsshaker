const assert = require("node:assert/strict");
const { test } = require("node:test");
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
    failure(() => graph({ "e.js": 'import("./x")' }, "e.js", {})),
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
