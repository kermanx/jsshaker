function read(value) {
  if (!value) throw report();
  return value;
}
function show(value) {
  log(read(value));
}
if (flag) show(0);
else show(3);
