function visit(value) { log(value); }
const first = "quadrantChart";
const second = "flowchart-elk";
log(first, second);
visit(first);
visit(second);

const shared = "three live uses";
log(shared, shared, shared);

let data = "one embedded payload shared by several readers";
if (!accept(data)) data = fallback(data);
log(data);
