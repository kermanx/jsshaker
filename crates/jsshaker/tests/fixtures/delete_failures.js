function attempt(fn) {
  try { effect(fn()); } catch (e) { effect(e.name); }
}

const frozen = { x: 1 };
Object.freeze(frozen);
attempt(() => delete frozen?.x);

const defined = {};
Object.defineProperty(defined, "x", { value: 1 });
attempt(() => delete defined.x);

attempt(() => delete "😀"?.[1]);
effect(delete "😀"?.[2]);
attempt(() => { delete []?.length; });
attempt(() => delete [1]?.length);

const absent = null;
effect(delete absent?.value.x);
attempt(() => delete (absent?.value).x);
attempt(() => delete ({ nested: null })?.nested[effect("key"), "x"]);

const proxy = new Proxy({}, {
  deleteProperty(_, key) { effect("delete trap", key); return false; }
});
attempt(() => delete proxy?.x);
