function target() {}
log(typeof Function.prototype);
try {
  Function.prototype.toString.call(null);
} catch (error) {
  log(error.name);
}
globalThis.ready = true;
globalThis.Function.prototype.extra = 7;
log(target.extra);
