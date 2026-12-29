// @mangle-only
const unused = 1;
class Box {
  constructor(value) {
    this.longProperty = value;
  }
}
const box = new Box(input);
consume(box.longProperty, box["longProperty"]);
