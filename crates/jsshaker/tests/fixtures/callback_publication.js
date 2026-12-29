function make(value) { return () => value; }
const shared = make(1), local = make(2);
function wrap() { return shared(); }
function read() { return [wrap(), local()]; }
function publish() { expose(shared); }
subscribe(read, publish);

function call(cb, n) {
  if (n) return call(cb, n - 1);
  return cb();
}
function direct() { return call(function (unused) { return 1; }, 0); }
function recurse() { return call(handler, 4); }
subscribe(direct, recurse);
