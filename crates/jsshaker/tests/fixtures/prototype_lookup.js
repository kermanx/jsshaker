log(Object.getPrototypeOf(left) === Object.getPrototypeOf(right));
log(({}).unrelated);
const root = arrayPath ? Object.getPrototypeOf([]).__proto__ : Object.getPrototypeOf(flag ? {} : { extra: 1 });
install(root);
log(({}).flag);
