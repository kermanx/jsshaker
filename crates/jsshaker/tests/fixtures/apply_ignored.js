// @smallest @minify
function run(count) {
  const args = { length: count, get 0() { log("first"); } };
  try { log((() => 42).apply(null, args)); } catch (e) { log(e.name); }
}
run(1);
run(1n);
