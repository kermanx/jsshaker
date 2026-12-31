# JsShaker

🪚 Code size optimizer for JavaScript.

https://github.com/kermanx/jsshaker

## WASM & N-API

```ts
import { shakeSingleModule, shakeMultiModule, shakeFsModule } from "jsshaker";
```

For multi-module inputs, missing static dependencies and syntax errors in the entry graph fail the build. If only a dynamic import can reach a broken module, the host rejects the promise when requested. JsShaker copies invalid JavaScript targets verbatim without minification or a generated source map.

In `shakeMultiModule`, a relative URL such as `./state.js?tab=1` can load the source indexed as `state.js`. A matching virtual ID takes precedence when the suffix contains no path separators. When different URLs identify separate instances of a file, JsShaker preserves the module graph and leaves evaluation to the host. An unknown local request can reach any indexed JavaScript file, even with a fixed template suffix, so these files are retained.

`shakeFsModule` takes a filesystem path for the entry. It resolves relative imports by URL pathname, so `./a%20b.js?rev=1` reads `a b.js`. Keep non-JavaScript assets such as JSON available to the host when deploying the output.

## CLI

```sh
pnpx jsshaker ./entry.js

# --preset(-p, optional): "safest" | "recommended" | "smallest" | "disabled" - Preset configuration (default: "recommended")
# --minify(-m, optional): boolean - Minify output (default: false)
# --outdir(-o, optional): string  - Output directory (default: ./out)
# --single(-s, optional): boolean - Shake as a single module (default: ./out.js)
```

## Rollup/Vite/Rolldown Plugin

https://www.npmjs.com/package/rollup-plugin-jsshaker
