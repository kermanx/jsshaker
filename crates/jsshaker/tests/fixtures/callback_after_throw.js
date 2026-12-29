let active = null;
function current() {
  if (active === null) throw Error();
  return active;
}
function read(x) {
  active = current();
  return { current: x };
}
function init() { active = {}; }
register(read, init);

let ready = false;
function load() {
  if (!ready) {
    ready = true;
    throw Error();
  }
  return 7;
}
expose(load);
