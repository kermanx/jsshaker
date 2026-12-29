function values(key) {
  return Object.values({ [key]: 1 });
}
log(values("field"));

function overwrite(first, last) {
  return Object.entries({ [first]: 1, other: 2, [last]: 3 });
}
log(overwrite("same", "same"));

function effects(key) {
  return { [(mark(), key)]: 0, [key]: notify(), keep: input }.keep;
}
log(effects("side"));
