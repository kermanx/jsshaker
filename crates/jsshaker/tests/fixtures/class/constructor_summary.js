function Shell() {}
function create(parent) {
  Shell.prototype = parent;
  return new Shell();
}
function build() {
  // Reach the per-site specialization limit before observing two different parents.
  create({}); create({}); create({}); create({});
  create({}); create({}); create({}); create({});
  return [create({ tag: 1 }).tag, create({ run: task }).run()];
}
log(build());

function Chain(n) {
  if (n > 0) {
    Chain.prototype = { value: n };
    return new Chain(n - 1);
  }
}
log(new Chain(4).value);
Chain.prototype = { value: 20 };
log(new Chain(0).value);
