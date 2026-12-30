function defineStore(id, setup, setupOptions) {
  const factory = typeof setup === "function";
  const options = factory ? setupOptions : setup;
  return () => factory ? start(id, options) : log(id, options);
}
globalThis.first = defineStore("a", () => {});
globalThis.second = defineStore("b", { state: input });
defineStore("unused", () => {}, {});

function highlighter(options) {
  effect();
  const { scope } = options || {};
  return scope;
}
highlighter();
log(highlighter({ scope: input }));
