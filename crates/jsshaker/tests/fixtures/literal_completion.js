function check(value) {
  if (fail) throw error;
  return value;
}
const item = { root: null, id: check(1) };
item.root = item;
log(item);

const pair = [0, check(2)];
pair[0] = 2;
log(pair[0]);

const visible = { value: 1 };
if (change) visible.value = 2;
log(visible.value);
