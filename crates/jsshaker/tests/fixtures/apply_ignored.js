// @minify
function ignore() { return 42; }
export function applyWithLength(count) {
  return ignore.apply(null, { length: count, get 0() { log("first"); } });
}
log(applyWithLength(1));
try { log(ignore.apply(null, { length: 1n })); } catch (e) { log(e.name); }
