class Pair {
  get #value() { return 1; }
  set #value(x) { log(x); }
  check(other) {
    this.#value = 8;
    return #value in other;
  }
}
const pair = new Pair();
log(pair.check({ ...pair }));
