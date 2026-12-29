import { normalize } from "node:path";
import type { NormalizedOutputOptions, OutputChunk, Plugin } from "rollup";
import {
  type Options as JsShakerOptions,
  shakeMultiModule,
  shakeSingleModule,
} from "jsshaker";
import { createFilter, type FilterPattern } from "unplugin-utils";

export interface Options {
  preset?: "safest" | "recommended" | "smallest" | "disabled";
  advanced?: boolean;
  minify?: boolean;
  showWarnings?: boolean;
  include?: FilterPattern;
  exclude?: FilterPattern;
}

function hasHashedNames({
  entryFileNames,
  chunkFileNames,
}: NormalizedOutputOptions) {
  // Naming functions can return a hash placeholder. Leave their output naming to Rollup.
  return [entryFileNames, chunkFileNames].some(
    (pattern) => typeof pattern !== "string" || /\[hash(?::\d+)?\]/.test(pattern),
  );
}

export default function rollupPluginJsShaker(
  pluginOptions: Options = {},
): Plugin {
  const filter = createFilter(
    pluginOptions.include ?? /\.[mc]?js$/,
    pluginOptions.exclude,
    { resolve: false },
  );
  const customFilter =
    pluginOptions.include != null || pluginOptions.exclude != null;
  let minify = pluginOptions.minify;

  function options(output: NormalizedOutputOptions): JsShakerOptions {
    return {
      preset: pluginOptions.preset,
      advanced: pluginOptions.advanced,
      jsx: "react",
      sourceMap: !!output.sourcemap,
      minify:
        "minify" in output
          ? !!output.minify && typeof output.minify === "object"
          : !!minify,
    };
  }

  function reportDiagnostics(
    diagnostics: string[],
    warn: (diagnostic: string) => void,
  ) {
    if (pluginOptions.showWarnings) {
      for (const diagnostic of diagnostics) warn(diagnostic);
    }
  }

  function shakeChunk(
    code: string,
    outputOptions: NormalizedOutputOptions,
    warn: (diagnostic: string) => void,
  ) {
    const { output, diagnostics } = shakeSingleModule(
      code,
      options(outputOptions),
    );
    reportDiagnostics(diagnostics, warn);
    return output;
  }

  return {
    name: "rollup-plugin-jsshaker",
    // @ts-expect-error Vite-specific hook
    apply: "build",
    // @ts-expect-error Vite-specific hook
    configResolved(config) {
      minify ??= config.build?.minify !== false;
    },
    renderChunk: {
      order: "post",
      handler(code, chunk, outputOptions) {
        const hashedNames = hasHashedNames(outputOptions);
        if (
          outputOptions.format !== "es" ||
          (!hashedNames && !outputOptions.sourcemap) ||
          (hashedNames && customFilter) ||
          !filter(chunk.fileName)
        ) {
          return null;
        }

        // Return per-chunk changes here so the bundler can compose maps and hash the emitted code.
        const output = shakeChunk(code, outputOptions, (diagnostic) =>
          this.warn(diagnostic),
        );
        if (outputOptions.sourcemap && !output.sourceMapJson) return null;
        return { code: output.code, map: output.sourceMapJson ?? null };
      },
    },
    generateBundle: {
      order: "post",
      handler(outputOptions, bundle) {
        if (outputOptions.format !== "es") return;

        const chunks = Object.values(bundle).filter(
          (output): output is OutputChunk => output.type === "chunk",
        );
        const selected = chunks.filter((chunk) => filter(chunk.fileName));
        if (selected.length === 0) return;

        const hashedNames = hasHashedNames(outputOptions);
        if (hashedNames && customFilter) {
          if (
            outputOptions.sourcemap ||
            chunks.some((chunk) => chunk.fileName !== chunk.preliminaryFileName)
          ) {
            this.warn(
              "JsShaker needs fixed names to apply filename filters to this output.",
            );
            return;
          }
        } else if (outputOptions.sourcemap || hashedNames) {
          return;
        }

        const selectedNames = new Set(selected.map((chunk) => chunk.fileName));
        const crossesFilter = chunks.some((chunk) =>
          [...chunk.imports, ...chunk.dynamicImports].some(
            (dependency) =>
              bundle[dependency]?.type === "chunk" &&
              selectedNames.has(dependency) !== selectedNames.has(chunk.fileName),
          ),
        );
        if (crossesFilter) {
          // Code on either side of the filter may use the other side's exports at runtime.
          for (const chunk of selected) {
            chunk.code = shakeChunk(chunk.code, outputOptions, (diagnostic) =>
              this.warn(diagnostic),
            ).code;
          }
          return;
        }

        const roots = new Set<string>();
        const sources = Object.fromEntries(
          selected.map((chunk) => {
            const { fileName, isEntry, isDynamicEntry, isImplicitEntry } = chunk;
            if (isEntry || isDynamicEntry || isImplicitEntry) roots.add(fileName);
            for (const target of chunk.dynamicImports) {
              if (selectedNames.has(target)) roots.add(target);
            }
            return [normalize(fileName), chunk.code];
          }),
        );
        if (roots.size === 0) return;

        let entryFileName = "___entry___.js";
        while (Object.hasOwn(sources, entryFileName)) {
          entryFileName = `_${entryFileName}`;
        }
        sources[entryFileName] = Array.from(
          roots,
          (fileName, index) =>
            `export * as e${index} from ${JSON.stringify(`./${fileName}`)};`,
        ).join("\n");

        let shaken: ReturnType<typeof shakeMultiModule>;
        try {
          shaken = shakeMultiModule(
            sources,
            entryFileName,
            options(outputOptions),
          );
        } catch (error) {
          // Rollup permits relative external imports that the in-memory resolver cannot follow.
          if (
            !(error instanceof Error) ||
            !error.message.startsWith("Cannot resolve module ")
          ) {
            throw error;
          }
          this.warn(
            `JsShaker kept the original chunks because a relative import could not be resolved. ${error.message}`,
          );
          return;
        }
        reportDiagnostics(shaken.diagnostics, (diagnostic) => this.warn(diagnostic));

        for (const chunk of selected) {
          const output = shaken.output[normalize(chunk.fileName)];
          if (output) chunk.code = output.code;
        }
      },
    },
  };
}
