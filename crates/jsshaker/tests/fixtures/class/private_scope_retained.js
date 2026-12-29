export class Base {
  #value = 'base';
  read() { return this.#value; }
}
export class Derived extends Base {
  #value = 'derived';
  readDerived() { return this.#value; }
}

export class Outer {
  #value = 'outer';
  make() {
    return class extends (this.#value, class {}) {
      #value = 'inner';
      read() { return this.#value; }
    };
  }
}
