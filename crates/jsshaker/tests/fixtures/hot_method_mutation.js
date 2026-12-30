function run() {
  const left = { set(n) { this.value = n; } };
  const right = { set(n) { this.value = n; } };
  function put(i) {
    left.set(i);
    if (i === 10) log(left.value);
    right.set(i);
  }
  put(1), put(2), put(3), put(4), put(5), put(6), put(7), put(8), put(9);
  delete left.value;
  Object.freeze(right);
  put(10);
}
run();
