const maybe = {};
if (ready) maybe[1] = 10;
const full = { 1: 20 };
const source = pick ? maybe : full;
log({ ...source }[1] ?? 0);
log(Object.assign({ 1: 5 }, source)[1] ?? missing());
