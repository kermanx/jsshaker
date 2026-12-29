function pump(n, delay) {
  if (n) pump(n - 1);
  else if (delay) later(delay);
}
pump(3);

function visit(n, callback) {
  if (n) visit(n - 1);
  else if (callback) callback();
}
visit(3);
queue(visit);
