const target = {};
Object.defineProperty(target, "x", {
  get() { console.log("get"); return this.value + 1; },
  set(value) { console.log("set"); this.value = value; },
});
target.x = 2;
console.log(target.x);
console.log(Object.hasOwn({ ...target }, "x"));

Object.defineProperty({}, "x", {
  get value() { console.log("read descriptor"); return 1; }
});
const descriptor = new Proxy({ value: 5 }, {
  get(target, key) { console.log(key); return Reflect.get(target, key); }
});
const object = {};
Object.defineProperty(object, "x", descriptor);
console.log(object.x);

const fields = { value: 1 };
function readDefinition() {
  const target = {};
  Object.defineProperty(target, "x", fields);
  return target.x;
}
readDefinition();
fields.value = 2;
console.log(readDefinition());
