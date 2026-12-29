function shape(props, normalize) {
  if (!normalize) fallback(props);
  return props.id;
}
function create(props) { return shape(props, true); }
function row(id) { return create({ id }); }
subscribe(() => [
  row(1), row(2), row(3), row(4), row(5),
  row(6), row(7), row(8), row(9)
]);
