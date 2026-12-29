const empty = {};
const unused = empty[readKey()];

function library() {}
function has(key) {
  if (library[key]) use(key);
}
has(input);
