const assigned = { title: 1, title: 2 };
assigned.title = next;
log(assigned);

const removed = { count: 1, ...{ count: 2 } };
delete removed.count;
log(removed);

log(Object.keys({ ...(flag ? { x: 1 } : {}), b: 2, x: 3 }));

const conditional = { a: 1, b: 2, [flag ? "z" : "a"]: 3 };
conditional.a = 5;
log(Object.values(conditional));
