function f() {}
console.log(Object.hasOwn(f, "length"), Object.hasOwn(f, "name"));
console.log(Object.prototype.hasOwnProperty.call(f, "length"), Object.prototype.hasOwnProperty.call(f, "name"));
console.log("name" in f, "length" in f);
console.log(Object.getOwnPropertyDescriptor(f, "name").enumerable, Object.getOwnPropertyDescriptor(f, "length").configurable);

delete f.name;
console.log(Object.hasOwn(f, "name"), Object.hasOwn(f, "length"));
Object.defineProperty(f, "name", { value: "restored", configurable: true });
console.log(Object.hasOwn(f, "name"), f.name, f.length);
