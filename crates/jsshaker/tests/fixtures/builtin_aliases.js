const create = Object.create;
expose({ methods: [create] });
log(create.call(null, null, 3));

const keys = Object.keys;
log(root.Object === Object, Object.getOwnPropertyNames({}), Object.is(1, 1));
expose(() => Object);
log(keys.apply(null, [{}], 3), Object.is(1, 1));
