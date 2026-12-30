function enabled(value) { return !!value; }
log(enabled(input || true), enabled(input && false), enabled(input));

let current = input && false;
function label() { return current ? "on" : "off"; }
log(label());
current = input;
log(label());
