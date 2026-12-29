function ready() { return true; }
function probe(item) { ready.call(item); }
function warm() {
  probe(1); probe(2); probe(3); probe(4); probe(5);
  probe(6); probe(7); probe(8); probe(9);
}
warm();
log(ready.call(input) ? "ready" : "waiting");
