function read() {
  const { item: { id } } = state;
  return id;
}
if (early) read();
let state = { item: { id: 7 }, unused: 1 };
publish(read);

function assign() {
  let id;
  ({ id } = record);
  return id;
}
if (before) assign();
var record = { id: 3, unused: 1 };
publish(assign);

function check() {
  const [] = values;
}
if (empty) check();
var values = [1];
publish(check);

function copy() {
  const { ...rest } = row;
  return rest.page;
}
if (preview) copy();
let row = { page: 12 };
publish(copy);

publish(() => { const { meta: {} } = { meta: null }; });
