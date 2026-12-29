class Base {
  x = 1;
  constructor() { console.log("base", this.x); }
}
class Explicit extends Base {
  x = 2;
  constructor() {
    console.log("before");
    super();
    console.log("after", this.x);
  }
}
class Implicit extends Base {
  x = this.x + 2;
}
console.log(new Explicit().x, new Implicit().x);

class Replacement {
  constructor(x) { return { x }; }
}
class Child extends Replacement {
  y = this.x + 1;
  constructor(x) {
    const init = () => super(x);
    console.log("receiver", init().y);
    this.z = this.y + 1;
  }
}
class Grandchild extends Child {
  sum = this.x + this.y + this.z;
}
console.log(new Grandchild(10).sum);

class Optional extends class {} {
  field = console.log("field");
  constructor(skip) {
    if (skip) return {};
    console.log("before field");
    super();
  }
}
new Optional(process.argv.length > 2);

class Conditional extends Replacement {
  doubled = this.x * 2;
  constructor(flag) {
    if (flag) super(3);
    else super(4);
  }
}
console.log(new Conditional(process.argv.length > 2).doubled);
