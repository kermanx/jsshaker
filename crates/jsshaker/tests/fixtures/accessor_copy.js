let reads = 0;
const copy = {
  ...{
    get b() { return ++reads; },
    get a() { return ++reads; },
  },
};
log(copy.b, copy.a);

Object.values({ get a() { expose(this); }, b: 1 });

let writes = 0;
Object.assign({
  set b(value) { log(++writes, value); },
  set a(value) { log(++writes, value); },
}, { b: 1, a: 2 });
