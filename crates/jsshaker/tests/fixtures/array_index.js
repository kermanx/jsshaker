console.log(Object.hasOwn([,], '0'), Object.hasOwn([1], '00'));
console.log(Object.hasOwn([1], '+0'), Object.hasOwn([1], '-0'));
console.log(Object.hasOwn([undefined], '0'), Object.hasOwn([...[,]], '0'));
console.log(Object.hasOwn({ ...[, undefined] }, '0'));

const [...collected] = [,];
console.log(Object.hasOwn(collected, '0'));

const grown = [1];
grown.length = 3;
console.log(grown.length, Object.hasOwn(grown, '1'), grown[1]);

const sparse = [];
sparse[2] = undefined;
console.log(sparse.length, Object.hasOwn(sparse, '0'), Object.hasOwn(sparse, '2'));

const resized = [1, 2];
resized.length = globalThis.parseInt('0');
console.log(resized.length, Object.hasOwn(resized, '0'), resized[0]);

const named = [1];
named['00'] = 2;
named[4294967295] = 3;
console.log(named[0], named['00'], named[4294967295], named.length);
