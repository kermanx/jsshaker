function store(setup, options) {
  const value = setup ? options : input;
  return () => setup ? start(value) : log(value);
}
globalThis.first = store(true);
globalThis.second = store(false);
store(true, {});

function read(options) {
  effect();
  const { name } = options || {};
  return name;
}
read();
log(read({ name: input }));
