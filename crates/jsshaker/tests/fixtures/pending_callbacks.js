function each(fn) { fn(); }
function count() {
  let n = 0;
  each(() => n++);
  return n;
}
expose({ each, count });

function Run(fn) { fn(); }
function check() {
  let ready = false;
  new Run(() => { ready = true; });
  if (ready) done();
}
expose(check, Run);
