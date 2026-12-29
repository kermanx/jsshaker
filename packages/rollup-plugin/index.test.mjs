import assert from "node:assert/strict";
import { SourceMap } from "node:module";
import test from "node:test";
import { rollup } from "rollup";
import jsShaker from "./index.ts";

async function generate(sources, input, plugin, outputOptions = {}, inputOptions = {}) {
  const bundle = await rollup({
    input,
    treeshake: false,
    ...inputOptions,
    plugins: [
      {
        name: "fixture",
        resolveId(id) {
          if (sources[id] === false) return { id, external: true };
          return Object.hasOwn(sources, id) ? id : null;
        },
        load(id) {
          return sources[id];
        },
      },
      plugin,
    ],
  });
  try {
    return (await bundle.generate({
      format: "es",
      entryFileNames: "[name].js",
      chunkFileNames: "[name].js",
      ...outputOptions,
    })).output;
  } finally {
    await bundle.close();
  }
}

function codeByName(output) {
  return Object.fromEntries(
    output.filter((item) => item.type === "chunk").map(({ fileName, code }) => [fileName, code]),
  );
}

test("leaves an output with no matching chunks intact", async () => {
  const output = await generate({ entry: "console.log(40 + 2)" }, "entry", jsShaker({ advanced: true }), {
    entryFileNames: "x",
  });
  assert.deepEqual(codeByName(output), { x: "console.log(40 + 2);\n" });
});

test("preserves both entry interfaces with an escaped filename and a virtual name collision", async () => {
  const output = await generate(
    { ___entry___: "export const answer = 40 + 2", 'quo"ted': "export default 6 * 7" },
    ["___entry___", 'quo"ted'],
    jsShaker({ advanced: true }),
    { sanitizeFileName: false },
  );
  assert.deepEqual(codeByName(output), {
    "___entry___.js": "const answer = 42;\nexport { answer };\n",
    'quo"ted.js': "var quo_ted = 42;\nexport { quo_ted as default };\n",
  });
});

test("keeps independent entries free to read shared state before or after a write", async () => {
  const output = await generate(
    {
      a: "import { set } from 'shared'; set(3)",
      b: "import { v } from 'shared'; console.log(v)",
      shared: "export let v = 1; export function set(x) { v = x }",
    },
    ["a", "b"],
    jsShaker({ advanced: true }),
    { manualChunks: { shared: ["shared"] } },
  );
  assert.deepEqual(codeByName(output), {
    "a.js": 'import { s as set } from "./shared.js";\nset(3);\n',
    "b.js": 'import { v } from "./shared.js";\nconsole.log(v);\n',
    "shared.js": 'let v = 1;\nfunction set(x) {\n\tv = x;\n}\nexport { set as s, v };\n',
  });
});

test("shakes a complete graph and preserves shared and lazy bindings across a filter boundary", async () => {
  const sources = {
    entry: "import { seed } from 'shared'; import { skipped } from 'skip'; console.log(seed + 2, skipped); export { late } from 'skip';",
    skip: "import { seed } from 'shared'; export const skipped = seed + 2; export const late = () => import('lazy')",
    shared: "export const seed = 40",
    lazy: "export default 6 * 7; export const live = 'la' + 'zy'",
  };
  const names = { manualChunks: { shared: ["shared"], skip: ["skip"] }, hoistTransitiveImports: false };
  const input = "entry";
  const complete = await generate(sources, input, jsShaker({ advanced: true }), names);
  const filtered = await generate(sources, input, jsShaker({ advanced: true, exclude: "skip.js" }), names);
  assert.deepEqual(codeByName(complete), {
    "entry.js": 'import {} from "./shared.js";\nimport {} from "./skip.js";\nexport { l as late } from "./skip.js";\nconsole.log(42, 42);\n',
    "shared.js": '',
    "skip.js": 'import {} from "./shared.js";\nconst late = () => import("./lazy.js");\nexport { late as l };\n',
    "lazy.js": 'var lazy = 42;\nconst live = "lazy";\nexport { lazy as default, live };\n',
  });
  assert.deepEqual(codeByName(filtered), {
    "entry.js": 'import { s as seed } from "./shared.js";\nimport { s as skipped } from "./skip.js";\nexport { l as late } from "./skip.js";\nconsole.log(seed + 2, skipped);\n',
    "shared.js": 'const seed = 40;\nexport { seed as s };\n',
    "skip.js": "import { s as seed } from './shared.js';\n\nconst skipped = seed + 2; const late = () => import('./lazy.js');\n\nexport { late as l, skipped as s };\n",
    "lazy.js": 'var lazy = 42;\nconst live = "lazy";\nexport { lazy as default, live };\n',
  });
});

test("a separately optimized chunk can observe a sibling's global writes", async () => {
  const sources = {
    entry: "import 'read'; import 'patch'",
    read: "await 0; console.log(typeof Math.abs(-1), 6 * 7)",
    patch: "Math.abs = () => false",
  };
  const hashed = { entryFileNames: "[name]-[hash].js" };
  for (const { exclude, ...mode } of [hashed, { sourcemap: "hidden" }, { exclude: "**/patch.js" }]) {
    const output = await generate(
      sources,
      "entry",
      jsShaker({ advanced: true, exclude }),
      { preserveModules: true, ...mode },
    );
    assert.equal(
      output.find((chunk) => chunk.facadeModuleId === "read").code,
      "await 0;\nconsole.log(typeof Math.abs(-1), 42);\n",
    );
  }
  const [alone] = await generate(sources, "read", jsShaker({ advanced: true }), hashed);
  assert.equal(alone.code, 'await 0;\nconsole.log("number", 42);\n');
});

test("composes original source mappings and hashes the optimized chunk", async () => {
  const sources = { entry: "const folded = 40 + 2;\nexport { folded };\n" };
  const names = { entryFileNames: "[name]-[hash].js" };
  const code = "const folded = 42;\nexport { folded };\n";
  const [chunk, map] = await generate(sources, "entry", jsShaker({ advanced: true }), {
    ...names,
    sourcemap: true,
  });
  const [expected] = await generate(sources, "entry", {
    name: "reference-render",
    renderChunk: () => code,
  }, names);
  assert.equal(chunk.fileName, expected.fileName);
  assert.equal(chunk.code, code + `//# sourceMappingURL=${map.fileName}\n`);
  assert.equal(map.source, chunk.map.toString());
  assert.deepEqual(chunk.map.sourcesContent, [sources.entry]);
  assert.deepEqual(new SourceMap(JSON.parse(map.source)).findEntry(0, 15), {
    generatedLine: 0,
    generatedColumn: 15,
    originalSource: "entry",
    originalLine: 0,
    originalColumn: 15,
    name: undefined,
  });
});

test("does not rewrite finalized hashes when a filename filter needs the final name", async () => {
  const warnings = [];
  const [chunk] = await generate(
    { entry: "console.log(40 + 2)" },
    "entry",
    jsShaker({ advanced: true, include: /entry-.*\.js$/ }),
    { entryFileNames: "nested/[name]-[hash:8].js" },
    { onwarn: ({ message }) => warnings.push(message) },
  );
  assert.equal(chunk.code, "console.log(40 + 2);\n");
  assert.match(warnings.join("\n"), /needs fixed names/);
});

test("keeps the Rollup output when the graph imports an external relative file", async () => {
  const warnings = [];
  const output = await generate(
    { entry: "import './external.js'; console.log(40 + 2)", "./external.js": false },
    "entry",
    jsShaker({ advanced: true }),
    {},
    { onwarn: ({ message }) => warnings.push(message) },
  );
  assert.deepEqual(codeByName(output), {
    "entry.js": "import './external.js';\n\nconsole.log(40 + 2);\n",
  });
  assert.match(warnings.join("\n"), /Cannot resolve module "\.\/external\.js"/);
});

test("keeps the named global in an IIFE output", async () => {
  const output = await generate(
    { entry: "export default 40 + 2" },
    "entry",
    jsShaker({ advanced: true }),
    { format: "iife", name: "fixture" },
  );
  assert.equal(output[0].code, `var fixture = (function () {
	'use strict';

	var entry = 40 + 2;

	return entry;

})();
`);
});
