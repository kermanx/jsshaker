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
  write('failed', 'xfail.js\nxpass.js\n');
  write('test/xfail.js', 'throw new Error("known failure");');
  write('test/listed.js', '0;');
  write('test/eval.js', 'eval("0");');
  write('test/pass.js', '0;');
  write('test/xpass.js', '0;');
  write('test/mixed.js', `
    function check() {
      if (!Object.getOwnPropertyDescriptor(arguments, 'callee').get) return;
      const error = new RangeError('original failure');
      Object.defineProperty(error, 'stack', { get() { throw new Error('formatting failure'); } });
      Object.defineProperty(error, 'message', { get() { throw new Error('formatting failure'); } });
      throw error;
    }
    check();
  `);
  write('ignored.json', JSON.stringify(['pass.js', 'prefix-pass.js', 'listed.js', 'eval.js', 'xfail.js', 'xpass.js', 'mixed.js']));
  write('ignored2.txt', 'pass.js\t|\tremove\nxfail.js\t|\tnote mentioning pass.js\nmixed.js\t|\tone failed variant\n');

  const run = (args: string[], status = 0) => {
    const result = spawnSync(process.execPath, [join(directory, 'test262.mts'), ...args], {
      env: { ...process.env, CI: 'true', NUM_WORKERS: '1', TEST262: directory, UPDATE_MODE: '1' },
      encoding: 'utf8',
      timeout: 30_000,
    });
    assert.ifError(result.error);
    assert.equal(result.status, status, result.stdout + result.stderr);
    return stripVTControlCharacters(result.stdout + result.stderr);
  };
  const summary = (output: string) => output.slice(output.lastIndexOf('\nTotal ') + 1).trimEnd().split('\n');
  const diagnosticLines = (output: string) => output.split('\n').map((line) => line.trim())
    .filter((line) => /^(FAIL |RangeError: )/.test(line)).sort();

  const full = run(['--no-fast'], 1);
  assert.deepEqual(summary(full), [
    'Total 12, 3 passed, 4 skipped, 3 failed, 2 XFAIL, 0 pending',
    'Skip summary: total=4 (33.33% of 12 tests). Unskipped: 8 (66.67%)',
    '- engine262 skips: 2 (16.67%)',
    '  engine262 by reason:',
    '    - skip-list: 2 (16.67%)',
    '- jsshaker skips: 2 (16.67%)',
    '  jsshaker by reason:',
    '    - feature-disabled (eval): 2 (16.67%)',
    'Updated ignored tests, removed 2 entries.',
  ]);

  const diagnostics = [
    'FAIL  mixed.js',
    'FAIL  xpass.js The test is declared to be failed, but passed.',
    'RangeError: original failure',
  ];
  assert.deepEqual({
    terminal: diagnosticLines(full),
    log: diagnosticLines(read('last-failed.log')),
    failedList: read('last-failed-list'),
  }, { terminal: diagnostics, log: diagnostics, failedList: 'mixed.js\n' });
  assert.deepEqual({
    ignored: JSON.parse(read('ignored.json')),
    ignored2: read('ignored2.txt'),
  }, {
    ignored: ['prefix-pass.js', 'listed.js', 'eval.js', 'xfail.js', 'xpass.js', 'mixed.js'],
    ignored2: 'xfail.js\t|\tnote mentioning pass.js\nmixed.js\t|\tone failed variant\n',
  });

  assert.deepEqual(summary(run(['--features', 'unused-feature', 'pass.js'])), [
    'Total 0, 0 passed, 0 skipped, 0 failed, 0 XFAIL, 0 pending',
    'Skip summary: total=0 (0.00% of 0 tests). Unskipped: 0 (0.00%)',
    '- engine262 skips: 0 (0.00%)',
    '- jsshaker skips: 0 (0.00%)',
    'Updated ignored tests, removed 0 entries.',
  ]);

  write('test262-worker.mts', 'process.on("message", () => process.exit(0));');
  assert.equal(run(['pass.js'], 1), 'Worker 0 exited unexpectedly with code 0\n');
});
