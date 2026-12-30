{
  const x = { [Symbol.toPrimitive](hint) { console.log(hint); return 2; } };
  x == null;
  x === 1;
  x == 1;
  ~x;
}

function add(value) {
  try {
    value + 1n;
    console.log("ok");
  } catch (e) {
    console.log(e.name);
  }
}
add(0n);
add(1);

function divide(x) {
  console.log("attempt");
  return 1n / x;
}
divide(2n);
console.log(divide(3n));

export function probe(kind) {
  1n + "x";
  2n / 1n;
  1n < 1;
  if (kind === 0) 1n >>> 0n;
  if (kind === 1) 1n ** -1n;
  if (kind === 2) { let n = 5n; n %= 0n; }
  if (kind === 3) +1n;
  if (kind === 4) { let key = Symbol(); key++; }
}
