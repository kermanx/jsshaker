if ("汉".length === 1) console.log("one BMP code unit");
console.log("💡".length, "汉💡字"[3], "💡"[1].charCodeAt(0), "abc"[-0]);
console.log("abc"["01"], "abc"[""], "abc"["+0"], "abc"["-0"], "abc"["0.5"], "abc"["0x1"]);
console.log(Object.hasOwn("💡", "1"), Object.hasOwn("💡", "01"), Object.hasOwn("💡", "+0"));

const properties = { ..."汉💡字" };
console.log(properties[0], properties[1].charCodeAt(0), properties[2].charCodeAt(0), properties[3]);

const points = [..."汉💡字"];
console.log(points.length, points[0], points[1], points[2]);
const [first, second] = "💡汉";
console.log(first, second);

const surrogate = "\uD800";
console.log(surrogate.length, surrogate[0].charCodeAt(0), Object.hasOwn(surrogate, "0"));
console.log(`\uDC00`.charCodeAt(0), `${"a"}\uD800`.charCodeAt(1));
