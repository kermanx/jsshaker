// @safest
function check(run) {
  try { run(); } catch (error) { log(error.name); }
}
check(() => Object.create(0));
check(() => Object.create(null, null));
check(() => Object.create(null, { x: { get() {}, value: 1 } }));
check(() => Object.values(null));
check(() => Object.entries(maybe ? {} : undefined));

let reads = 0;
Object.create(null, { x: { get value() { return ++reads; } } });
log(reads);
Object.create(null);
