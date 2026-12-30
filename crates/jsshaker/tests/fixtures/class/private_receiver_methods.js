class Base {
  constructor(receiver) { return receiver; }
}
class Derived extends Base {
  #value() { return 42; }
  get #current() { return this.#value(); }
  static read(receiver) { return receiver.#current; }
}
class WithInitializer extends Base {
  observed = this.#value();
  #value() { return 7; }
}
const receiver = Object.preventExtensions({});
const instance = new Derived(receiver);
log(instance === receiver, Derived.read(instance));
log(new WithInitializer({}).observed);
