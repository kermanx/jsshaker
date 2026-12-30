// @smallest
function isRef(x) { return x ? x.ref === true : false; }
function unwrap(x) { return isRef(x) ? x.value : x; }
function check(x) { return x ? (x === true).enabled : false; }
function select(x) { return x || false; }
publish(isRef, unwrap, check, select);
if (unwrap(false)) unused();
if (unwrap(true)) live();
log(check(true), select("this long literal should only occur at the call"));
