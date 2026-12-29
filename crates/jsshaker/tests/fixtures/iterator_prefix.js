const source = flag ? [1] : [1, 2];
const copy = [...source, 9];
log(copy.length, copy[1]);

function rest(head, ...tail) { log(head, tail.length, tail[0]); }
rest(...source, 3);

let count = 0;
for (const item of flag ? [] : [1]) count++;
log(count);
