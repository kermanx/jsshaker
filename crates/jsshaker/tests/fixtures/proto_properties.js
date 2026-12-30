const __proto__ = source();
publish({ __proto__, __proto__: null });
log(Object.hasOwn({ __proto__ }, "__proto__"));
log(({ "__proto__": { inherited: 1 } }).inherited);

const o = {
  get ["__proto__"]() { trace("get"); return 0 },
  set ["__proto__"](v) { trace("set", v) },
};
o.__proto__ ||= 5;

const defined = {};
Object.defineProperty(defined, "__proto__", { get() { throw failure } });
defined.__proto__;
