function f() {}
function read() { return f.extra; }
log(read());
Function.prototype.extra = 5;
log(read());
Object.defineProperty(Function.prototype, "observed", {
  get() { log("get"); },
  set(value) { log(value); }
});
f.observed = 7;
f.observed;
