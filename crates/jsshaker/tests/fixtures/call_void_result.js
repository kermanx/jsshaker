const next = nativeFrame ? cb => request(cb) : cb => delay(() => cb(now()));
function tick(t) {
  draw(t);
  if (again()) next(tick);
}
export function play() { next(tick); }

function update() { return void notify(); }
observe(update(), (() => {})());
