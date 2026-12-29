export function main(a) {
  for(let k in a) { }
  for(let k in g) { }
  for(g in a) { }

  for(let k in a) { effect() }

  for(let k in a) { effect(k) }

  const pure = () => a
  for(let k in { x: 1, y: pure() }) { effect(k) }
}

let first = true;
for (const key in { b: 1, a: 2 }) {
  if (first) {
    first = false;
    continue;
  }
  if (key === "a") effect(key);
}
