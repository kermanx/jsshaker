const schedule = nativeTimer
  ? function (cb) { later(() => cb(1)); }
  : cb => hook(cb);
export function render() {
  const tick = () => schedule(tick);
  schedule(tick);
}
