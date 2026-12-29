// @no-constant-folding
function read(missing, inherited) {
  const { [missing]: a, [inherited]: b } = {};
  console.log(a, typeof b);
}
read("absent", "toString");
