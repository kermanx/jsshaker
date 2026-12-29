const min = Math.min;
log(min === Math.max, Object.is(Date.now, min));
switch (choose ? min : Math.max) {
  case min: log("min"); break;
  default: log("max");
}
