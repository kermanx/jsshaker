const iterable = {
  get [Symbol.iterator]() { log("iterator"); return null; },
};
function noop() {}
try {
  noop(log("before"), ...iterable, log("after"));
} catch (e) {
  log(e.name);
}
new noop(...{ *[Symbol.iterator]() { log("constructed"); } });
