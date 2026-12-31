function Fail() { throw "stop"; }
try {
  Array.of.call(Fail);
} catch (error) {
  log(error);
}

Array.fromAsync({ async *[Symbol.asyncIterator]() { log("start"); yield 1; } });
