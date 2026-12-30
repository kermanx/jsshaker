class Counter {
  value = 1;
  read(n) { return n ? this.read(n - 1) : this.value; }
  unused() { log("unused"); }
}
const counter = new Counter();
log(counter.read(4));
counter.value = 3;
log(counter.read(5));

function visit(n, fire = true) {
  if (n) return this.visit(n - 1, fire);
  if (fire) this.run();
}
const first = { visit, run() { log(1); } };
const second = { visit, get run() { log("get"); return () => log(2); } };
first.visit(4, false);
second.visit(4);
