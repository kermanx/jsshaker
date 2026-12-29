const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');

const binding = process.argv[2];
if (!binding) throw new Error('usage: node compare_function_own_name_length.cjs /path/to/jsshaker.node');

const fixture = path.join(__dirname, 'fixtures/function_own_name_length.js');
const source = fs.readFileSync(fixture, 'utf8');
const reference = execFileSync(process.execPath, [fixture], { encoding: 'utf8' });
const shaken = require(path.resolve(binding)).shakeSingleModule(source, {
  preset: 'recommended',
  minify: false,
  advanced: true,
}).output.code;

let shakenOutput = '';
vm.runInNewContext(shaken, {
  console: { log: (...values) => { shakenOutput += `${values.join(' ')}\n`; } },
});
assert.equal(shakenOutput, reference);
process.stdout.write(reference);
