const slot = { api: null };
(function install(target) {
  const api = { read() { log("read"); }, write() { log("write"); } };
  if (target != null) target.api = api;
  else publish(api);
})(slot);
slot.api.read();

const holder = { get value() { log("get"); return []; } };
log(undefined == holder.value, 0 == null, null == void sideEffect());

export function check(value) {
  return [(value ?? {}) == null, undefined != value, (value || {}) == null];
}
