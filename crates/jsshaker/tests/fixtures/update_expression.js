export function f1() {
  let a = 1;
  a++;
  effect(a, a++, ++a);
  a++;
  effect(a);
  if (unknown) a++;
  effect(a);
}

export function f2() {
  let b = { value: 1 };
  b.value++;
  effect(b.value, b.value++, ++b.value);
  b.value++;
  effect(b.value);
  if (unknown) b.value++;
  effect(b.value);
}

export function f3() {
  let c = { value: 1 };
  c.value++;
  c[unknown]++;
  c[(effect(), 'value')]++;
}

let bigint = 1n;
if (++bigint === 2n) effect("bigint prefix");

let bigintPostfix = 2n;
effect(bigintPostfix--);

export function numericString(flag) {
  let value = flag ? "4" : "8";
  return ++value;
}

export function unknownNumeric(value) {
  let unused = value;
  unused++;
  return value--;
}
