const box = {};
Object.setPrototypeOf(box, { get read() { log("get"); return 3; } });
log(box.read);

const target = {};
target.__proto__ = { set write(value) { log(value); } };
target.write = 4;

const item = { __proto__: { get value() { log("old"); } } };
if (flag) Object.setPrototypeOf(item, null);
item.value;

const base = {};
expose(Object.create(base));
Object.setPrototypeOf(base, { visible: 1 });
