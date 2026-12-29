function Color() {}
function extend(parent, key) {
  const child = Object.create(parent.prototype);
  child[key] = 1;
  return child;
}
use(extend(Color, first));
extend(Color, second);

const dict = Object.create(null);
dict[key] = 2;
