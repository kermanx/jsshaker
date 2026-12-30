class Counter {
  value = 1;
  read(n) { return n ? this.read(n - 1) : this.value; }
  unused() { log("unused"); }
}
const counter = new Counter();
log(counter.read(4));
counter.value = 3;
log(counter.read(5));
