function tail(head, ...items) {
  return items;
}
const afterPair = (first = 1, second, ...items) => items;
log(tail(1, 2, 3), tail(4), afterPair(...args));
