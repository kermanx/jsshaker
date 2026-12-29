const obj = { set x(value) { unused(value) }, y: 1 };
log(obj[flag ? "x" : "y"], { ...obj });
const paired = { set n(value) { log(value) }, get n() { return 2 } };
paired.n = 3;
log(Object.keys(paired));
