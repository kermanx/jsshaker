import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { stripVTControlCharacters } from 'node:util';

test('reports Test262 results and updates only fully passing ignore entries', (t) => {
  const directory = mkdtempSync(join(import.meta.dirname, '.runner-test-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  for (const file of ['test262.mts', 'test262-runner.mts', 'test262-worker.mts', 'base.mts', 'tui.mts', 'module.mts']) {
    copyFileSync(join(import.meta.dirname, file), join(directory, file));
  }
  mkdirSync(join(directory, 'test'));
  mkdirSync(join(directory, 'harness'));
  const write = (file: string, content = '') => writeFileSync(join(directory, file), content);
  const read = (file: string) => readFileSync(join(directory, file), 'utf8');
  for (const file of ['features', 'slow', 'slow-ci', 'harness/assert.js', 'harness/sta.js']) {
    write(file);
  }
  write('skip', 'listed.js\n');
  write('failed', 'xfail.js\n');
  write('test/xfail.js', 'throw new Error("known failure");');
  write('test/listed.js', '0;');
  write('test/eval.js', 'eval("0");');
  write('test/pass.js', '0;');

  const retained = ['prefix-pass.js', 'listed.js', 'eval.js', 'xfail.js'];
  const ignoreLine = (file: string) => `${file}\t|\tnote mentioning pass.js\n`;
  write('ignored.json', JSON.stringify(['pass.js', ...retained]));
  write('ignored2.txt', ['pass.js', ...retained].map(ignoreLine).join(''));

  const run = (args: string[], status = 0) => {
    const result = spawnSync(process.execPath, [join(directory, 'test262.mts'), ...args], {
      env: { ...process.env, CI: 'true', NUM_WORKERS: '1', TEST262: directory, UPDATE_MODE: '1' },
      encoding: 'utf8',
      timeout: 30_000,
    });
    assert.ifError(result.error);
    assert.equal(result.status, status, result.stdout + result.stderr);
    return stripVTControlCharacters(result.stdout);
  };
  const totals = (output: string) => output.match(/^Total .*$/gm)?.at(-1);

  const full = run(['--no-fast']);
  assert.equal(totals(full), 'Total 8, 2 passed, 4 skipped, 0 failed, 2 XFAIL, 0 pending');
  assert.deepEqual(full.match(/^- (?:engine262|jsshaker) skips: .+$/gm), [
    '- engine262 skips: 2 (25.00%)',
    '- jsshaker skips: 2 (25.00%)',
  ]);
  assert.deepEqual(JSON.parse(read('ignored.json')), retained);
  assert.equal(read('ignored2.txt'), retained.map(ignoreLine).join(''));

  const empty = run(['--features', 'unused-feature', 'pass.js']);
  assert.equal(totals(empty), 'Total 0, 0 passed, 0 skipped, 0 failed, 0 XFAIL, 0 pending');
  assert.match(empty, /^Skip summary: total=0 \(0\.00% of 0 tests\)\. Unskipped: 0 \(0\.00%\)$/m);

  write('test/error.js', `
    const error = new RangeError('original failure');
    Object.defineProperty(error, 'stack', { get() { throw new Error('formatting failure'); } });
    Object.defineProperty(error, 'message', { get() { throw new Error('formatting failure'); } });
    throw error;
  `);
  const failed = run(['--strict-only', 'error.js'], 1);
  assert.equal(totals(failed), 'Total 1, 0 passed, 0 skipped, 1 failed, 0 XFAIL, 0 pending');
  assert.match(failed, /^  RangeError: original failure$/m);
});
