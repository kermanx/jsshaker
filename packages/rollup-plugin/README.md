# roll-plugin-jsshaker

The Rollup/Rolldown/Vite plugin for [JsShaker](https://github.com/kermanx/jsshaker), an experimental code size optimizer for JavaScript based on [the Oxc parser](https://oxc.rs).

## Usage

```bash
npm install -D rollup-plugin-jsshaker
```

```js
import JsShaker from "rollup-plugin-jsshaker";

export default {
  // ...
  plugins: [JsShaker()],
};
```

For a single ES entry with fixed filenames and no source maps, JsShaker can
optimize across chunks. Independent entries and chunks that import across a
filename filter are optimized separately. With source maps or hash-based names,
JsShaker runs during rendering so the bundler can compose maps and hashes.
Set fixed `entryFileNames` and `chunkFileNames` to use filename filters on outputs
that would otherwise use hash-based names.
