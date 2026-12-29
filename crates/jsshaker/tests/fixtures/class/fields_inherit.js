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
