// @script
function Base() {}
const unused = Base.bind();
unused.prototype = {};

for (let i = 0; i < 1; i++) {
  const bound = Base.bind(undefined, i);
  bound.prototype = {};
  class Derived extends bound {}
  assert.sameValue(Object.getPrototypeOf(new Derived()), Derived.prototype);
}

const defined = Base.bind();
Object.defineProperty(defined, "prototype", { value: {} });
class Defined extends defined {}
assert.sameValue(Object.getPrototypeOf(new Defined()), Defined.prototype);
