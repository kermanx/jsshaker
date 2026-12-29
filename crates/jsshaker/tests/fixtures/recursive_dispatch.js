function left(items, f) { return f(items[0]); }
function right(items, f) { return f(items[1]); }
function map(items, f) {
  if (typeof f !== "function") throw 0;
  return (choose ? left : right)(items, f);
}
function walk(x) {
  if (x.children) return map(x.children, walk);
  return x;
}
expose(right);
log(walk(root));
