class Unused {}
console.log("module", typeof this);

class Base {
  static inherited = 17;
  static get value() { return this.tag; }
  static method() { return this.tag; }
}

let capture;
class Outer extends Base {
  static tag = 2;
  static {
    class Inner extends class { static inherited = 99; } {
      [(capture = () => this, console.log("key", this.tag, super.inherited), "key")]() {}
      static tag = 3;
      static { console.log("inner", this.tag, super.inherited); }
    }
    console.log("outer", this.tag, super.inherited);
  }
  static later = () => [this.tag, super.inherited, super.value, super.method()];
}
console.log("closure", capture() === Outer, Outer.later());

class Computed {
  [(console.log("module computed", this), "key")]() {}
  [(await Promise.resolve(console.log("await key")), "key2")]() {}
}
console.log("module", typeof this);
