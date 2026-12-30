function first(x) { return x; }
log(first.apply(null, {
  get length() { log("length"); return 2; },
  0: 7,
  get 1() { log("last"); },
  get [Symbol.iterator]() { throw "not iterable"; }
}));
log((function() { return arguments.length; }).apply(null, { length: "2", 1: 8 }));
log(first.apply(null, null));

try { (() => 42).apply(null, "x"); } catch (e) { log(e.name); }
try { first.apply(null, { length: 1, get 0() { throw 3; } }); } catch (e) { log(e); }
try { first.call.call(0, log("arg")); } catch (e) { log(e.name); }
try { first.bind.call(null); } catch (e) { log(e.name); }
