export function cycle() {
  const a = {};
  Object.setPrototypeOf(a, Object.create(a));
  return a.value;
}
export function frozen() {
  const a = {};
  Object.freeze(a);
  a.__proto__ = {};
}
export function invalid() {
  Object.setPrototypeOf({}, 0);
}
