#!/usr/bin/env node

const { parseArgs } = require("node:util");
const { shakeFsModule, shakeSingleModule } = require("./index.js");
const { writeFile, mkdir, readFile, readdir, lstat } = require("node:fs/promises");
const { join, dirname, relative, resolve, isAbsolute, sep } = require("node:path");

(async () => {
  const { values, positionals } = parseArgs({
    options: {
      preset: {
        type: "string",
        short: "p",
      },
      minify: {
        type: "boolean",
        short: "m",
      },
      outdir: {
        type: "string",
        short: "o",
      },
      single: {
        type: "boolean",
        short: "s",
      },
    },
    allowPositionals: true,
    strict: false,
  });

  if (positionals.length !== 1) {
    throw new Error("Must provide exactly one entry js file path.");
  }

  const options = {
    preset: values.preset,
    minify: values.minify,
  };

  const entry = positionals[0];
  const result = values.single
    ? shakeSingleModule(await readFile(entry, "utf-8"), options)
    : shakeFsModule(entry, options);

  for (const message of result.diagnostics) {
    console.warn(message);
  }
  if (values.single) {
    await writeFile(values.outdir || "out.js", result.output.code, {
      flag: values.outdir ? "w" : "wx",
    });
    return;
  }

  const cwd = process.cwd();
  const outdir = resolve(values.outdir || "out");
  const outputs = Object.entries(result.output).map(([path, { code }]) => {
    const relativePath = relative(cwd, path);
    if (
      !relativePath ||
      isAbsolute(relativePath) ||
      relativePath === ".." ||
      relativePath.startsWith(`..${sep}`)
    ) {
      throw new Error(`Module path ${path} must be inside the working directory`);
    }
    return [join(outdir, relativePath), code];
  });

  await mkdir(outdir, { recursive: true });
  if (!(await lstat(outdir)).isDirectory() || (await readdir(outdir)).length !== 0) {
    throw new Error(`Expected an empty output directory at ${outdir}`);
  }

  for (const [path, code] of outputs) {
    await mkdir(dirname(path), { recursive: true });
    console.log("Writing", path);
    await writeFile(path, code, { flag: "wx" });
  }
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
