function read(x) { return x + 1; }
function write(x) { return x * 2; }
const external = {
  get value() { expose(read); },
  set value(v) { expose(write); },
};
const local = {
  get value() { return read(1); },
  set value(v) { log(write(v)); },
};
const target = flag ? local : external;
log(target.value);
target.value = 3;
