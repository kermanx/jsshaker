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

const hidden = {};
Object.defineProperty(hidden, "x", { value: 1, configurable: true });
delete hidden.x;
hidden.x = 2;
for (const key in hidden) console.log(key);
console.log(({ ...hidden }).x);

const proto = {};
Object.defineProperty(proto, "x", {
  get() { console.log("read"); return 4; },
  set(v) { console.log("write", v); }
});
const node = Object.create(proto);
function update(fn) { node.x = fn(node.x); }
update(x => x + 7);
console.log(node.x);

const child = Object.create({ get x() { return 6; } });
try { child.x = 10; } catch { console.log("getter only"); }
console.log(child.x, Object.hasOwn(child, "x"));

const fixed = {};
Object.defineProperty(fixed, "x", { value: 7 });
try { fixed.x = 3; } catch { console.log("readonly"); }
console.log(fixed.x);

const middle = Object.create(proto);
Object.defineProperty(middle, "x", { value: 1, writable: true });
const leaf = Object.create(middle);
leaf.x = 8;
console.log(leaf.x, middle.x);

function rename(fn) {
  return Object.defineProperty(fn, "name", { value: "renamed", configurable: true });
}
function unused() { console.log("never called"); }
const conditional = Object.create({ x: 0 });
if (flag) {
  rename(unused);
  Object.defineProperty(conditional, "x", { value: 1 });
}
console.log(conditional.x);
