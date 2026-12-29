const handler = function original(unused, option = 1, value) { return value; };
if (flag) Object.defineProperty(handler, "name", { value: "custom" });
console.log(handler.name, handler.length, handler(1, 2, input));

function dispatch(fn) { return fn.length > 1 ? fn(1, 2) : fn(0); }
console.log(dispatch((value, context) => value));

const api = { process(input, options) {}, listener: () => {} };
const bound = api.process.bind(api, 1);
console.log(bound.name, bound.length, api.listener.name);

const C = class Task {
  constructor(id) {}
  run() {}
  callback = () => {};
};
console.log(C.name, C.length, new C().run.name, new C().callback.name);
