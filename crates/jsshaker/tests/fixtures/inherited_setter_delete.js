class Model {
  set value(x) { this.saved = x; }
}
const model = new Model();
if (remove) delete Model.prototype.value;
model.value = 7;
log(model.saved, model.value);

const proto = { set value(x) { this.saved = x; } };
const child = Object.create(proto);
delete child.value;
child.value = 3;
log(child.saved, Object.hasOwn(child, "value"));
