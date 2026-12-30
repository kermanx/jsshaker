function target() {}
log(typeof Function.prototype);
globalThis.ready = true;
globalThis.Function.prototype.extra = 7;
log(target.extra);
