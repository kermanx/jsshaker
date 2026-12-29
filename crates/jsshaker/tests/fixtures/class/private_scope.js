class Base {
  #value = 'base';
  read() { return this.#value; }
}
class Derived extends Base {
  #value = 'derived';
  readDerived() { return this.#value; }
}
class Leaf extends Derived {
  #value = 'leaf';
  readLeaf() { return this.#value; }
}

const leaf = new Leaf();
console.log(leaf.read(), leaf.readDerived(), leaf.readLeaf());

class Outer {
  #secret = 'outer';
  makeReader() {
    return class Reader {
      #own = 'inner';
      read(outer) { return [outer.#secret, this.#own]; }
    };
  }
}
const reader = new (new Outer().makeReader())();
console.log(reader.read(new Outer()).join(','));
