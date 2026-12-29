let start = false, finish = false;
function step(n) {
  if (n === 9) unreachable();
  if (n === 2) step(1);
  else if (n === 1) start = true;
  else finish = true;
  report(n);
}
register(() => { if (start) step(0); }, () => { if (finish) done(); });
step(2);
