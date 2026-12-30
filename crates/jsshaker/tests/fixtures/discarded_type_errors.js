export function read() {
  try { null[key()]; } catch (e) { log(e.name); }
}
export function write() {
  const missing = undefined;
  missing.field = value();
}
export function invoke(flag) {
  try { (flag ? 0 : false)(arg()); } catch (e) { log(e.name); }
}
export function build() {
  const Ctor = null;
  new Ctor();
}
export function tag() {
  (0)`tag${value()}`;
}
