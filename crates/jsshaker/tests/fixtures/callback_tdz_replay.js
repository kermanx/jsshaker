function attach() {
  try {
    register(v => { x = v; y = v; if (v) attach(); });
    let x = 0, y = 0;
    fire();
    log(x, y);
  } catch (e) { fail(e); }
}
let ready = false;
register(() => { if (ready) attach(); });
ready = true;
