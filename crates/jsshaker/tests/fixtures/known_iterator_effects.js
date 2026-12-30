// @smallest
const items = { *[Symbol.iterator]() { log("step"); } };
[...items];
Array.from(items);
for (const value of items) {}
