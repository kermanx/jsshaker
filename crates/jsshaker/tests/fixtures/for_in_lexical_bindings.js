{
  let key = "outer";
  let fromDefault, fromBody;
  for (let [key, unused = fromDefault = () => key] in { ["😀"]: 0 }) {
    fromBody = () => key;
  }
  console.log(key, fromDefault(), fromBody());
}

{
  let first, last;
  for (const [head, tail = () => head] in { ab: 0, z: 0 }) {
    if (!first) first = () => head;
    last = tail;
  }
  console.log(first(), last());
}

for (const [, , , , tail = "fallback"] in { ["💡💡💡💡"]: 0 }) {
  console.log(tail);
}

export function captureForInHead() {
  let closure;
  for (let key in (closure = () => typeof key, {})) {}
  return closure;
}

function readForInHead(flag) {
  const object = {};
  for (const value in flag ? { value } : object) {}
  console.log("finished");
}
readForInHead(false);
try {
  readForInHead(true);
} catch (error) {
  console.log(error.name);
}

export function writeForInHead() {
  for (let key in (key = "too early", {})) {}
}
