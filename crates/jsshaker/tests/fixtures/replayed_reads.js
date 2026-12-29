export function stream() {
  let active, last;
  function draw(from, point) {
    if (from == null) clear();
    else log(point);
  }
  return [
    () => { if (active) log(last); },
    () => { active = true; },
    () => {
      draw(null, 42);
      expose(draw);
      last = 1;
    },
  ];
}
