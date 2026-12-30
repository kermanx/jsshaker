const steps = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
const sink = {
  unused() { log("unused"); },
  emit(i, kind) { if (i === 10) log(kind); }
};
function render() {
  for (const i of steps) {
    sink.emit(i, "first");
    sink.emit(i, "second");
  }
}
render();

function testDelete() {
  const item = { write(n) { this.value = n; } };
  for (const i of steps) {
    item.write(i);
    if (i === 9) delete item.value;
  }
  log(item.value);
}
testDelete();

function testFreeze() {
  const target = { write(n) { this.value = n; } };
  for (const i of steps) {
    target.write(i);
    if (i === 9) Object.freeze(target);
  }
}
testFreeze();
