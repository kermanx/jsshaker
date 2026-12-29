{
  const base = {};
  const key = { toString() { console.log("key"); return "x"; } };
  const right = () => 4;
  base[key] = right();
}

{
  const base = { x: 2 };
  const key = { toString() { console.log("key"); return "x"; } };
  const right = () => (console.log("rhs"), {
    valueOf() { console.log("number"); return 3; },
  });
  base[key] *= right();
}

{
  const base = { set x(value) { console.log("set"); } };
  const right = () => 1;
  base.x = right();
}

{
  const base = { x: 1 };
  const key = { toString() { console.log("key"); return "x"; } };
  const right = () => 5;
  base[key] &&= right();
}

{
  const base = {};
  const right = () => 0;
  base.x = right();
}
