const literal = { a: 1, b: 2 };
literal.a = 3;
console.log(Object.keys(literal));

const writes = {};
writes.a = 1;
writes.b = 2;
writes.a = 3;
console.log(JSON.stringify(writes));

const duplicate = { a: 1, b: 2, a: 3 };
console.log(Object.keys({ ...duplicate }));
delete literal.a;
literal.a = 4;
console.log(Object.keys(literal));

let n = 0;
class Pair {
  ["a"] = ++n;
  b = ++n;
  constructor() { this.a = ++n; }
}
const pair = new Pair();
console.log(n, JSON.stringify(pair));

const maybe = {};
if (flag) maybe.a = 1;
maybe.b = 2;
maybe.a = 3;
console.log(Object.keys(maybe));
