Object.prototype.run = () => log("called");
({}).run();

Object.defineProperty(Object.prototype, "value", {
  set(v) { log(v); }
});
const item = Object.create(Object.prototype);
item.value = 42;
log(item.value ?? "missing");
