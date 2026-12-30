// @smallest
install(Object.prototype);
const a = [4, , 6];
log(a[0], a.length, a[1] ?? 3);
log([].flag ?? 2, [][key]);

const sparse = [,];
sparse[0] = 9;
log(sparse[0]);
const [first = 1] = [,];
log(first);
