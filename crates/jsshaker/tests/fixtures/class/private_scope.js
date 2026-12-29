function layer(Base, value) {
  return class extends Base {
    #x = value;
    read() { return super.read() + this.#x; }
  };
}
class Root { read() { return ""; } }
const First = layer(Root, "A");
const Second = layer(First, "B");
console.log(new Second().read());

class Outer {
  #secret = "outer";
  make() {
    return class {
      #own = "inner";
      read(outer) { return outer.#secret + this.#own; }
    };
  }
}
const Inner = new Outer().make();
console.log(new Inner().read(new Outer()));

class Hidden { #x = 1; }
const obj = new Hidden();
console.log(obj["__#private__x"], { ...obj });
