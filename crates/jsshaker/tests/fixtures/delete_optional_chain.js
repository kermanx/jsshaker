const direct = { x: 1 };
delete direct?.x;
effect(Object.hasOwn(direct, "x"));

const nested = {
  get middle() {
    effect("middle");
    return {
      get last() {
        effect("unexpected getter");
      },
    };
  },
};
effect(delete (nested?.middle[effect("key"), "last"]));

const absent = null;
effect(delete absent?.missing[effect("unexpected key")]);

export function remove(o) {
  return delete o?.nested[effect("conditional key"), "x"];
}

export function removeAfterChain(o) {
  return delete (o?.nested).x;
}

const computedKey = {
  toString() {
    effect("coercion");
    return "x";
  },
};
const computed = { x: 1 };
effect(delete computed?.[computedKey]);
