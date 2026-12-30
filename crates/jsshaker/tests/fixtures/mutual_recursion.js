function left(value) {
  emit(value);
  if (again()) right(true);
}
function right(x) {
  left(x !== undefined ? x : defaultValue);
}
publish([() => left(), () => right()]);
