JSON.parse('{"id": 1, "id": 2}');
JSON.parse(42);
try {
  JSON.parse('[1,]');
} catch (error) {
  log(error.name);
}
assert.throws(SyntaxError, () => { JSON.parse(Infinity); });
assert.throws(TypeError, () => { JSON.parse(Symbol()); });
JSON.parse({ toString() { log("coerce"); return "0"; } });
JSON.parse("1", (key, value) => log(key, value));
export function check(text) {
  JSON.parse(text);
}
