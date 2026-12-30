const first = {};
const second = {};
let next = first;
let after = second;
const iterable = {
  [Symbol.iterator]() {
    let index = 0;
    return {
      next() {
        return index++ < 2 ? { done: false, value: index } : { done: true };
      },
    };
  },
};
const mapped = Array.from(iterable, () => {
  const result = next;
  next = after;
  after = null;
  return result;
});
assert.sameValue(mapped.length, 2);
assert.sameValue(mapped[0], first);
assert.sameValue(mapped[1], second);
