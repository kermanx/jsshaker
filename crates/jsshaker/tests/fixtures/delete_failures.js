const frozen = { x: 1 };
Object.freeze(frozen);
try {
  effect(delete frozen?.x);
} catch (error) {
  effect("frozen", error.name);
}

const defined = {};
Object.defineProperty(defined, "x", { value: 1 });
try {
  delete defined.x;
} catch (error) {
  effect("descriptor", error.name, defined.x);
}

try {
  delete "😀"?.[1];
} catch (error) {
  effect("string index", error.name);
}
effect(delete "😀"?.[2]);

try {
  delete [1]?.length;
} catch (error) {
  effect("array length", error.name);
}
try {
  effect(delete ([1, 2, 3])?.length);
} catch (error) {
  effect("array length result", error.name);
}

const absent = null;
effect(delete absent?.value.x);
try {
  delete (absent?.value).x;
} catch (error) {
  effect("chain boundary", error.name);
}

try {
  delete ({ nested: null })?.nested[effect("key"), "x"];
} catch (error) {
  effect("null receiver", error.name);
}

const proxy = new Proxy({}, {
  deleteProperty(target, key) {
    effect("delete trap", key);
    return false;
  },
});
try {
  effect(delete proxy?.x);
} catch (error) {
  effect("proxy", error.name);
}
