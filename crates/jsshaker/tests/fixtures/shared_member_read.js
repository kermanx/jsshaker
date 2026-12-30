function read() {
  return state.value;
}
if (early) read();
var state = { value: 7, unused: 1 };
publish(read);

function first() {
  return rows[0].id;
}
if (early) first();
const rows = [{ id: 3, unused: 1 }];
publish(first);
