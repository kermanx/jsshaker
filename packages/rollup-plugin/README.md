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

JsShaker optimizes ES output across chunks when the build uses fixed names and
disables source maps. With source maps or hash-based names, it optimizes each
chunk during rendering so the bundler can produce accurate mappings and hashes.
Set fixed `entryFileNames` and `chunkFileNames` to use filename filters on outputs
that would otherwise use hash-based names.
