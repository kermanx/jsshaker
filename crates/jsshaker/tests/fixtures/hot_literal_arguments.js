function emit(value, key, fallback) {
  out(key === "src" ? value : fallback);
}
function pick(index) {
  if (index === 10) done();
}
function render() {
  for (const i of [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]) {
    emit(i, "src", "unused");
    pick.call(0, i);
  }
}
render();
