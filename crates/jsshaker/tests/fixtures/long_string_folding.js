function visit(value) { log(value); }
const first = "quadrantChart";
const second = "flowchart-elk";
log(first, second);
visit(first);
visit(second);

const shared = "three live uses";
log(shared, shared, shared);
