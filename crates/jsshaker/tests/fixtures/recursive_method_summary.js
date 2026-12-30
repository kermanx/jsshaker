class Counter {
  value = 1;
  read(n, reset) {
    if (reset) this.reset();
    return n ? this.read(n - 1, false) : this.value;
  }
  reset() { this.value = 0; }
}
const counter = new Counter();
log(counter.read(4));
counter.value = 3;
log(counter.read(5));
const second = new Counter();
second.value = 7;
log(second.read(4));
