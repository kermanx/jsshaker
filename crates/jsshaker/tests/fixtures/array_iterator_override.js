function first([value]) { return value; }
log(first([1]));
Array.prototype[Symbol.iterator] = function* () {
  yield 42;
};
log(first([1]));
