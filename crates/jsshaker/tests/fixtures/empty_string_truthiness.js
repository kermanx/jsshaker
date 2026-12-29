function label(base, modifier) {
  if (modifier) base += "--" + modifier;
  return base;
}
log(label(input, ""), label(input, size));

function fallback(key) { return key || defaultKey; }
log(fallback("" + ""), fallback(key));
