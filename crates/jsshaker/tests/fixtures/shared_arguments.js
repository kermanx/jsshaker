function read(n, x) {
  if (n) return read(n - 1, 4);
  return x;
}
log(read(5), read(0, ...prefix, 8), read(...(flag ? [0] : []), 0, 9));

const first = value => value;
expose(first);
log(first(1, effect(), 3));
