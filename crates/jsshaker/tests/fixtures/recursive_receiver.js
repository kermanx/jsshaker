function read(n) {
  if (n) return read.call({ id: 1 }, n - 1);
  return this.id;
}
read.call({ id: 0 }, 4);
log(read.call({ id: 42 }, 0));
expose(read);

function mark(n) {
  if (n) mark.call({}, n - 1);
  else this.done = true;
}
mark.call({}, 4);
const target = {};
mark.call(target, 0);
log(target.done);
