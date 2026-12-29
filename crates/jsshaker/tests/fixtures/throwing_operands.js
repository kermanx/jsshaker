function clip(a, b) {
  return Math.max(a.x, b.x);
}
export function draw(a) {
  return clip(a);
}
export function read(key) {
  const missing = null;
  consume(missing[key].value());
}
export function build() {
  const ctor = undefined;
  consume(new ctor());
}
export function invoke() {
  const f = 3;
  consume(f());
}
