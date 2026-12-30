const sink = {
  unused() { log("unused"); },
  emit(i, kind) { if (i === 10) log(kind); }
};
function render() {
  function row(i) {
    sink.emit(i, "first");
    sink.emit(i, "second");
  }
  row(1), row(2), row(3), row(4), row(5), row(6), row(7), row(8), row(9), row(10);
}
render();
