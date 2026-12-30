function same(value) { return value === target; }
const item = { unused: 1, side: effect() };
const alias = item;
log(same(item), same(alias));

const box = { unused: 1, check() { log(this === target); } };
box.check();
box.check();

function forward(value) { return value; }
const obj = { visible: 2 };
forward(obj);
expose(forward(obj));
