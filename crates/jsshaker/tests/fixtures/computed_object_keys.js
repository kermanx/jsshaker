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

const start = rtl ? "right" : "left";
const end = rtl ? "left" : "right";
log({ [start]: offset, [end]: 0 });

const inset = horizontal ? "top" : "left";
log({ left: 0, top: 0, [inset]: size });
