function read(key) {
  const first = { [key]: left, other: right };
  const last = { other: left, a: right };
  log(key, first[key], first.other, last.other, last[key]);
}
read("a");

const pair = { a: 1, b: 2 };
delete pair.absent;
log(Object.entries(pair));
