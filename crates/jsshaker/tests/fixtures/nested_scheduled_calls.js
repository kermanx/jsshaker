function schedule(cb, delay) {
  if (delay) later(delay);
  queue(cb);
}
function first() { schedule(second); }
function second() { schedule(done); }
register(() => schedule(first), () => schedule(second));
