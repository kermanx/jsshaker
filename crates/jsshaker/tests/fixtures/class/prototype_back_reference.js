class Shape {
  get isPath() { return this instanceof Path; }
}
class Path extends Shape {
  draw() { return "path"; }
}
export function create() { return new Path(); }

const parent = { current() { return child; } };
const child = { __proto__: parent, result() { return 17; } };
export function copy() { return Object.create(child); }
