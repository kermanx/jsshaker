export function literal() {
  const o = { a: 1, b: 2 };
  o.a = 3;
  return [Object.keys(o), JSON.stringify(o)];
}

export function writes() {
  const o = {};
  o.a = 1;
  o.b = 2;
  o.a = 3;
  return [Object.keys(o), JSON.stringify(o)];
}

export function duplicate_and_spread() {
  const o = { a: 1, b: 2, a: 3 };
  const p = { ...o };
  return [Object.keys(o), Object.keys(p)];
}

export function delete_and_readd() {
  const o = { a: 1, b: 2 };
  delete o.a;
  o.a = 3;
  return [Object.keys(o), JSON.stringify(o)];
}

export class C {
  a = 1;
  b = 2;
  constructor() { this.a = 3; }
}
export const class_order = [Object.keys(new C()), JSON.stringify(new C())];
