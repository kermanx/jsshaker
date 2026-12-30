let notify;
function withHandler(handler, run) {
  const before = notify;
  notify = handler;
  run();
  notify = before;
}
function receive(task) {
  let failed = false;
  withHandler(() => { failed = true; }, task);
  if (failed) recover();
}
publish(task => receive(task));
publish(() => notify?.());

const state = {};
publish(task => {
  let last;
  state.listener = { update(value) { last = value; } };
  task();
  log(last);
});
publish(value => state.listener?.update(value));
