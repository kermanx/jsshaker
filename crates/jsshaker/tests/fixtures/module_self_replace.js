if (skip) throw 1;
function type(value) {
  type = next => typeof next;
  return type(value);
}
log(type(""), type(1));
