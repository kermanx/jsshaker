const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { resolve } = require('node:path');

const addonPath = process.argv[2];
assert.ok(addonPath, 'pass the built .node addon path');
const { shakeMultiModule } = require(resolve(addonPath));
const modules = [
  ['entry.mjs', 'import { a } from "./a.mjs"; import { b } from "./b.mjs"; console.log(a, b);'],
  ['b.mjs', 'export const b = 2;'],
  ['a.mjs', 'export const a = 1;'],
];

function outputKeys(orderedModules) {
  const output = shakeMultiModule(Object.fromEntries(orderedModules), 'entry.mjs', {
    preset: 'recommended',
    advanced: true,
    minify: false,
  }).output;
  return Object.keys(output);
}

const observed = [
  outputKeys(modules),
  outputKeys(modules),
  outputKeys([...modules].reverse()),
];
const snapshot = JSON.parse(readFileSync(resolve(__dirname, 'multi-module-output-order.snap'), 'utf8'));
assert.deepStrictEqual(observed, snapshot);
