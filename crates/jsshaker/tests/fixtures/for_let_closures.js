{
  let initial, test;
  for (let x = 0, save = initial = () => x; (test = () => x, x++, false); ) {}
  console.log(initial(), test());
}

{
  let update, during;
  for (let [x, bump = update = () => ++x] = [1]; (during = () => x, update(), false); ) {}
  console.log(during(), update());
}

{
  let first, next;
  for (let i = read(), save = first = () => i; (next = () => i, i++, false); ) {}
  console.log(first(), next());
}
