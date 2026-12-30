// @minify
function ignore() { return 42; }
const args = {
  get length() { log("length"); return count; },
  get 0() { log("first"); return 1; }
};
log(ignore.apply(null, args));
try { log(ignore.apply(null, { length: 1n })); } catch (e) { log(e.name); }
