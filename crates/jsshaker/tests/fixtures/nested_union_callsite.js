function noop() {}
function left() { new noop(); }
function right() { return noop`item`; }
(choose() ? left : right)(read());

function logValue(value) { log(value); }
function silent() { noop(); }
(flag ? silent : logValue)(42);
