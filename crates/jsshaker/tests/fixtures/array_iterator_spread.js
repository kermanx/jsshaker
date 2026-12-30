// @smallest
[].__proto__[Symbol.iterator] = function* () { yield 42; };
function report(value) { log(value); }
report(...[0]);
for (const item of [1]) log(item);
