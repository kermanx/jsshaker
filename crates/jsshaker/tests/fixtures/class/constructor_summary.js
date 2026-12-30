function Shell() {}
function create(parent) {
  Shell.prototype = parent;
  return new Shell();
}
function build() {
  // Eight visits fill the specialization budget at new Shell().
  for (const tag of [1, 2, 3, 4, 5, 6, 7, 8]) create({ tag });
  return [create({ tag: 1 }).tag, create({ run: task }).run()];
}
log(build());
