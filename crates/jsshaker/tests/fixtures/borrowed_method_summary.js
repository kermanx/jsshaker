function visit(n, fire = true) {
  if (n) return fire ? this.visit(n - 1, true) : this.visit(n - 1, false);
  if (fire) this.run();
}
const first = { visit, run() { log(1); } };
const second = { visit, get run() { log("get"); return () => log(2); } };
first.visit(4, false);
second.visit(4, false);
second.visit(4);
