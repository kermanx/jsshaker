const iterable = {
  [Symbol.iterator]() {
    return {
      next: () => ({ get value() { log("read"); } }),
      return() { log("close"); return {}; },
    };
  },
};
const [, unused] = iterable;
