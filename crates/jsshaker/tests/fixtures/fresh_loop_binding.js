function scan(active) {
  let index = 0;
  if (active) while (next()) visit(index++);
  else first(index);
}
scan(true);
scan(false);
