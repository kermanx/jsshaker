// @smallest
let topLevel = 0;
queueMicrotask(() => (topLevel = 1));
await 0;
console.log(topLevel);

async function called() {
  let inside = 0;
  queueMicrotask(() => (inside = 1));
  await 0;
  console.log(inside);
}
called();

async function unused() {
  await 0;
  console.log("unused");
}
