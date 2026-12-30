function read(parse, map, consume) {
  touch();
  const [key] = parse();
  let value;
  [value] = map(key);
  consume(value);
}
read(() => [0], () => [1], () => {});
read(() => [input], key => [key], log);
