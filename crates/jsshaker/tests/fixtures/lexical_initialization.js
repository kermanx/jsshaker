function visit(first) {
  if (!first) count;
  let count = 0;
  while (more()) count++;
}

if (read) {
  visit(true);
  visit(false);
} else if (write) {
  value = effect();
  let value;
} else {
  Item = effect();
  class Item {}
}
