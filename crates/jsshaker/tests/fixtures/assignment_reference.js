{
  let i = 0;
  const a = [0, 0];
  a[i++] = i;
  if (a[0] === 1) console.log("ok");
}

{
  let a = { x: 0 };
  const original = a;
  a.x = (a = { x: 2 }, 1);
  console.log(original.x, a.x);
}

{
  (console.log("base"), {}).x = console.log("rhs");
  ({})[(console.log("key"), "x")] = console.log("rhs");
}

{
  let i = 0;
  const a = [3, 0];
  a[i++] += i;
  console.log(a[0], i);
  a[i++] ||= i;
  console.log(a[1], i);
}

{
  const a = {
    get x() {
      console.log("get");
      return 1;
    },
    set x(value) {
      console.log("set", value);
    },
  };
  a.x &&= 2;
}

{
  let i = 0;
  const a = [1, 1];
  [a[i++]] = [i];
  console.log(a[0], i);
}

{
  const key = {
    toString() {
      console.log("coerce");
      return "x";
    },
  };
  ({})[key] = console.log("rhs");
}
