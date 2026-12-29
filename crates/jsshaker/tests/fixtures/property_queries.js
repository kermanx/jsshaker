const proxy = new Proxy({}, {
  ownKeys() { console.log("keys"); return ["x"]; },
  getOwnPropertyDescriptor() { console.log("descriptor"); return { configurable: true }; },
  has() { console.log("has"); return false; },
});
Object.keys(proxy);
Object.hasOwn(proxy, "x");
Object.getOwnPropertyDescriptor(proxy, "x");
"x" in proxy;
"x" in Object.create(proxy);
for (const key in proxy) {}
({ ...proxy });
Object.freeze(new Proxy({}, {
  preventExtensions(t) { console.log("freeze"); return Reflect.preventExtensions(t); },
}));

const object = { a: 1, b: 1 };
delete object.a;
object.a = 1;
for (const key in object) console.log(key);

const source = { a: 1, b: 1 };
for (const key in source) {
  delete source.b;
  console.log(key);
}

try { "x" in 0; } catch { console.log("invalid receiver"); }
try { Object.keys(null); } catch { console.log("null receiver"); }
Object.keys({ get x() { console.log("unused getter"); } });

function named() {}
console.log(Object.hasOwn(named, "name"), Object.hasOwn(() => {}, "length"));
delete named.name;
console.log(Object.hasOwn(named, "name"), "name" in named);
