function paint(x) {
  if (!x) unreachable();
  log(x);
}

function palette(again) {
  var color = paint;
  function draw() {
    if (again) palette(false)();
    color(4);
  }
  return draw;
}
palette(true)();

function counter(again) {
  var n = 1;
  function read() {
    if (again) counter(false)();
    log(n);
  }
  read();
  n = 2;
  return read;
}
counter(true)();
