class Base {
  set value(input) { console.log("setter", input); }
  get readonly() { return 0; }
}
class Child extends Base {
  value = 1;
  readonly = 2;
  constructor() {
    super();
    this.value = 3;
  }
}
const child = new Child();
console.log(child.value, child.readonly, Object.hasOwn(child, "value"));

const target = {};
Object.defineProperty(target, "x", { value: 5, configurable: true });
class SharedBase {
  constructor() { return target; }
}
class SharedChild extends SharedBase {
  x = 2;
}
if (flag) new SharedChild();
console.log(target.x, Object.keys(target));

new class extends function () { return Math; } {
  abs = () => false;
}();
console.log(typeof Math.abs(-1));
