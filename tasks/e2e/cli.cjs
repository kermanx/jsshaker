const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve } = require("node:path");
const { test } = require("node:test");

const [rustCli, nodeCli] = process.argv.slice(2);
if (!rustCli || !nodeCli) throw new Error("Usage: node tasks/e2e/cli.cjs <rust-cli> <node-cli.js>");

const source = 'const unused = 1; console.log("kept");\n';
const cases = [
  ["Rust", [resolve(rustCli)], "entry.out.js"],
  ["Node", [process.execPath, resolve(nodeCli)], "out.js"],
];

for (const [name, command, singleOutput] of cases) {
  test(`${name} CLI output`, (t) => {
    const root = fs.realpathSync(fs.mkdtempSync(join(tmpdir(), "jsshaker-cli-")));
    t.after(() => fs.rmSync(root, { recursive: true, force: true }));
    const cwd = join(root, "project");
    for (const dir of ["src", "out", "empty"]) fs.mkdirSync(join(cwd, dir), { recursive: true });
    const write = (file, text) => fs.writeFileSync(join(cwd, file), text);
    const read = (file) => fs.readFileSync(join(cwd, file), "utf8");
    const run = (executable, args) => {
      const result = spawnSync(executable, args, { cwd, encoding: "utf8" });
      assert.ifError(result.error);
      return result;
    };
    const cli = (...args) => run(command[0], [...command.slice(1), ...args]);

    const entry = 'import "./dep.js";\n' + source;
    write("package.json", '{"type":"module"}');
    write("src/entry.js", entry);
    write("src/dep.js", 'console.log("dependency");');
    assert.equal(cli(join(cwd, "src/entry.js"), "-o", "out").status, 0);
    const graph = run(process.execPath, ["out/src/entry.js"]);
    assert.equal(graph.status, 0, graph.stderr);
    assert.equal(graph.stdout, "dependency\nkept\n");
    assert.equal(read("src/entry.js"), entry);
    if (name === "Rust") assert.match(read("out/src/entry.orig.js"), /const unused = 1/);

    write("out/src/entry.js", "keep this file");
    fs.symlinkSync(join(cwd, "empty"), join(cwd, "link"), "junction");
    assert.deepEqual(
      [
        cli("src/entry.js", "-o", "out").status, read("out/src/entry.js"),
        cli("src/entry.js", "-o", "link").status, fs.readdirSync(join(cwd, "empty")),
      ],
      [1, "keep this file", 1, []],
    );

    write("../outside.js", source);
    write("entry.js", 'import "../outside.js";\n' + source);
    for (const input of ["entry.js", "../outside.js", join(root, "outside.js")]) {
      const result = cli(input, "-o", "escape");
      assert.equal(result.status, 1);
      assert.match(result.stderr, /must be inside the working directory/);
    }
    assert.deepEqual(
      [fs.existsSync(join(cwd, "escape")), fs.existsSync(join(cwd, "outside.js")), read("../outside.js")],
      [false, false, source],
    );

    write("entry.js", 'import "./missing.js";');
    const invalid = cli("entry.js", "-o", "incomplete");
    assert.deepEqual([invalid.status, fs.existsSync(join(cwd, "incomplete"))], [1, false]);
    assert.match(invalid.stderr, /Cannot resolve module/);

    write("entry.js", source);
    assert.equal(cli("-s", "entry.js").status, 0);
    assert.equal(run(process.execPath, [singleOutput]).stdout, "kept\n");
    write(singleOutput, "keep this file");
    const implicit = cli("-s", "entry.js");
    const explicit = cli("-s", "entry.js", "-o", "entry.js");
    const missing = cli("-s", "missing.js", "-o", singleOutput);
    assert.deepEqual(
      [implicit.status, explicit.status, missing.status, read(singleOutput), read("entry.js") !== source],
      [1, 0, 1, "keep this file", true],
    );

    write("early.js", 'console.log("before"); value; let value; console.log("after");');
    assert.equal(cli("-s", "-m", "early.js", "-o", "early.min.js").status, 0);
    const early = run(process.execPath, ["early.min.js"]);
    assert.equal(read("early.min.js").includes("let value"), name === "Node");
    assert.deepEqual([early.status, early.stdout, /ReferenceError/.test(early.stderr)], [
      1, "before\n", true,
    ]);

    if (name === "Rust") {
      write("entry.js", "const value = 1; value = 2;");
      const copy = cli("-s", "--no-shake", "entry.js");
      assert.equal(copy.status, 0, copy.stderr);
      assert.doesNotMatch(copy.stderr, /Cannot assign to const/);
      assert.equal(read("entry.copy.js"), "const value = 1;\nvalue = 2;\n");

      write("entry.js", source);
      assert.equal(cli("-s", "-m", "--fn-stats", "entry.js").status, 0);
      assert.deepEqual(
        [read("entry.min.js").includes("\n"), run(process.execPath, ["entry.min.js"]).stdout],
        [false, "kept\n"],
      );
    }
  });
}
