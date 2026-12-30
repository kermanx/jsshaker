let last;
function touch() { last && mark(); last = read(); }
function render() {
  (function (info) { record(info.value); touch(); })({ value: 42 });
}
const events = { click() { render(); }, key() { render(); } };
function prime() { touch(); }
export { prime, events };
