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

  function options(
    output: NormalizedOutputOptions,
    externalGlobalWrites: boolean,
  ): JsShakerOptions {
    return {
      preset: pluginOptions.preset,
      advanced: pluginOptions.advanced,
      externalGlobalWrites,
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
    config: JsShakerOptions,
    warn: (diagnostic: string) => void,
  ) {
    const { output, diagnostics } = shakeSingleModule(code, config);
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
      handler(code, chunk, outputOptions, { chunks }) {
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
        const output = shakeChunk(
          code,
          options(outputOptions, Object.keys(chunks).length > 1),
          (diagnostic) => this.warn(diagnostic),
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
        const entries = selected.filter((chunk) => chunk.isEntry || chunk.isImplicitEntry);
        // Independent entries can execute in either order. A synthetic root
        // would make writes from the first entry appear definite in the next.
        if (crossesFilter || entries.length !== 1) {
          const config = options(outputOptions, chunks.length > 1);
          for (const chunk of selected) {
            chunk.code = shakeChunk(chunk.code, config, (diagnostic) =>
              this.warn(diagnostic),
            ).code;
          }
          return;
        }

        const sources = Object.fromEntries(
          selected.map((chunk) => [normalize(chunk.fileName), chunk.code]),
        );
        let shaken: ReturnType<typeof shakeMultiModule>;
        try {
          shaken = shakeMultiModule(
            sources,
            normalize(entries[0].fileName),
            options(outputOptions, selected.length !== chunks.length),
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
