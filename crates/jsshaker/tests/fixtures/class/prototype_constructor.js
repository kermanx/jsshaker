function Callable() {
  const fn = () => {};
  Object.setPrototypeOf(fn, this.constructor.prototype);
  return fn;
}
class Processor extends Callable {
  run() { return 7; }
}
log(new Processor().run());
log(Object.hasOwn(Callable.prototype, "constructor"), Object.keys(Callable.prototype));

function* gen() {}
async function task() {}
log(Object.hasOwn(gen.prototype, "constructor"), Object.hasOwn(task, "prototype"));
log(Object.hasOwn(Processor.prototype.run, "prototype"));
