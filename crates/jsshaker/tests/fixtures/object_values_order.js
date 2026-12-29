log(Object.values({ first: 1, second: 2, ...{ first: 3 } }));

const fields = { name: 1, "2": 2, age: 3 };
fields.name = input;
log(Object.values(fields));
