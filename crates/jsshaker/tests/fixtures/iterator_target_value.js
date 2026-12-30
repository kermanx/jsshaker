// @smallest
const items = [];
items[Symbol.iterator] = () => ({
  next: () => ({ get value() { throw "read"; } }),
});
let unused;
[unused] = items;
