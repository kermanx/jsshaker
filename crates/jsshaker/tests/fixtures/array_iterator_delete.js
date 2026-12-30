// @smallest
const proto = Reflect.getPrototypeOf([]);
delete proto[Symbol.iterator];
try {
  const [unused] = [1];
} catch (e) {
  log(e.name);
}
