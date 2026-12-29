function helper() { return 1; }
function wrap() { return helper(); }
function read() { return wrap(); }
function publish() { expose(helper); }
subscribe(read, publish);

function call(cb, n) {
  if (n) return call(cb, n - 1);
  return cb();
}
function direct() { return call(function (unused) { return 1; }, 0); }
function recurse() { return call(handler, 4); }
subscribe(direct, recurse);
