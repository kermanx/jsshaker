// @script @shared-globals
var registry = { add(name) { this[name] = true; }, has(name) { return this[name]; } };
registry.add("first");

function lookup() { return settings.title; }
const settings = { title: "public" };
