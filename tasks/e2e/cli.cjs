const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve } = require("node:path");
const { test } = require("node:test");

const [rustCli, nodeCli] = process.argv.slice(2);
if (!rustCli || !nodeCli) {
  throw new Error("Usage: node tasks/e2e/cli.cjs <rust-cli> <node-cli.js>");
}

const cases = [
  { name: "Rust", executable: resolve(rustCli), args: [], singleOutput: "entry.out.js" },
  { name: "Node", executable: process.execPath, args: [resolve(nodeCli)], singleOutput: "out.js" },
];
const source = 'const unused = 1; console.log("kept");\n';

function fixture(t, cli) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "jsshaker-cli-")));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const cwd = join(root, "project");
  mkdirSync(cwd);
  function run(...args) {
    const result = spawnSync(cli.executable, [...cli.args, ...args], { cwd, encoding: "utf8" });
    assert.ifError(result.error);
    return result;
  }
  return { root, cwd, run };
}

for (const cli of cases) {
  test(`${cli.name} writes absolute inputs inside the working directory to an empty output directory`, (t) => {
    const { cwd, run } = fixture(t, cli);
    const entry = join(cwd, "src", "entry.js");
    const dependency = join(cwd, "src", "dep.js");
    const entrySource = 'import "./dep.js";\n' + source;
    mkdirSync(join(cwd, "src"));
    mkdirSync(join(cwd, "out"));
    writeFileSync(entry, entrySource);
    writeFileSync(dependency, 'console.log("dependency");\n');

    const result = run(entry, "-o", "out");
    assert.equal(result.status, 0, result.stderr);
    const output = join(cwd, "out", "src", "entry.js");
    const generated = readFileSync(output, "utf8");
    assert.match(generated, /kept/);
    assert.equal(existsSync(join(cwd, "out", "src", "dep.js")), true);
    assert.equal(readFileSync(entry, "utf8"), entrySource);
    assert.notEqual(run(entry, "-o", "out").status, 0);
    assert.equal(readFileSync(output, "utf8"), generated);
  });

  test(`${cli.name} protects existing output files and symlink targets`, (t) => {
    const { cwd, run } = fixture(t, cli);
    writeFileSync(join(cwd, "entry.js"), source);
    mkdirSync(join(cwd, "out"));
    writeFileSync(join(cwd, "out", "entry.js"), "keep this file");
    assert.notEqual(run("entry.js", "-o", "out").status, 0);
    assert.equal(readFileSync(join(cwd, "out", "entry.js"), "utf8"), "keep this file");

    mkdirSync(join(cwd, "empty"));
    symlinkSync(join(cwd, "empty"), join(cwd, "link"), "junction");
    assert.notEqual(run("entry.js", "-o", "link").status, 0);
    assert.equal(existsSync(join(cwd, "empty", "entry.js")), false);
  });

  test(`${cli.name} rejects module paths outside the working directory before writing`, (t) => {
    const { root, cwd, run } = fixture(t, cli);
    const outside = join(root, "outside.js");
    writeFileSync(outside, source);
    writeFileSync(join(cwd, "entry.js"), 'import "../outside.js";\n' + source);
    for (const entry of ["entry.js", "../outside.js", outside]) {
      const result = run(entry, "-o", "out");
      assert.notEqual(result.status, 0);
      assert.match(result.stderr, /must be inside the working directory/);
      assert.equal(existsSync(join(cwd, "out")), false);
      assert.equal(existsSync(join(cwd, "outside.js")), false);
      assert.equal(readFileSync(outside, "utf8"), source);
    }
  });

  test(`${cli.name} single-file mode overwrites only an explicit output`, (t) => {
    const { cwd, run } = fixture(t, cli);
    const input = join(cwd, "entry.js");
    const output = join(cwd, cli.singleOutput);
    writeFileSync(input, source);

    const result = run("-s", "entry.js");
    assert.equal(result.status, 0, result.stderr);
    assert.match(readFileSync(output, "utf8"), /kept/);
    writeFileSync(output, "keep this file");
    assert.notEqual(run("-s", "entry.js").status, 0);
    assert.equal(readFileSync(output, "utf8"), "keep this file");

    const inPlace = run("-s", "entry.js", "-o", "entry.js");
    assert.equal(inPlace.status, 0, inPlace.stderr);
    assert.notEqual(readFileSync(input, "utf8"), source);
  });
}
