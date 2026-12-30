Object.defineProperty([].constructor.prototype, 1, {
  get() { log("get"); return 7; },
  set(value) { log("set", value); },
});
const items = [0,,2];
items[1] = 8;
log(items[1]);
