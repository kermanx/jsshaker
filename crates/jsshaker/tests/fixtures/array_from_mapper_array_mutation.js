const updatedSource = [1, 2, 3];
const updated = Array.from(updatedSource, (value, index) => {
  if (index === 0) updatedSource[1] = 9;
  return value;
})[1];

const deletedSource = [0, 1, 2, 3];
const shortened = Array.from(deletedSource, () => {
  deletedSource.pop();
  return 1;
}).length;

const plainLength = Array.from([1, 2]).length;
effect(updated, shortened, plainLength);
