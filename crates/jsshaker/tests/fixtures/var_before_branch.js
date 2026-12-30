function setup() {
  if (local === undefined) var local = {};
  local.name = input;
  return local;
}

const read = flag => {
  const get = () => value;
  const before = get();
  if (flag) var value = 1;
  return [before, get()];
};

class Box {
  constructor() {
    this.before = item;
    for (var item of [1, 2]) {}
    this.after = item;
  }
}
log(setup(), read(flag), new Box());
