const g = globalThis;
g.hostGetter;
log(Object.is(1, 1));

g.Object.is = () => false;
g.JSON.parse = () => log(2);
JSON.parse("0");
log(Object.is(1, 1));

delete g.Math;
log(typeof Math);
