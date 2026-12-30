function Chain(n) {
  if (n > 0) {
    Chain.prototype = { value: n };
    return new Chain(n - 1);
  }
}
log(new Chain(4).value);
Chain.prototype = { value: 20 };
log(new Chain(0).value);
