var slot;
const C = (slot = class {}, register(slot), slot);
const copy = C;
function later() { return { copy }; }
publish(later, C);

publish(early);
function early() { return through(); }
function through(x = before) { return x; }
var before = copy;

var target;
const held = (target = make(), register(target, () => held), target);
publish(held);

let source = read();
const saved = source;
[source] = values;
const local = read();
const captured = local;
publish(saved, source, local => [local, captured]);
