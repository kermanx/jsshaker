function render(next) { return next ? next() : "visible"; }
log(render(() => render(() => open ? render() : null)));

const count = n => n ? count.bind(null, n - 1)() : 7;
log(count(1) ? "yes" : "no", count(3) ? "yes" : "no");

function Box(n) {
  if (n) return new Box(n - 1);
  this.value = 1;
}
log(show ? new Box(2).value : null);
