const [, second = "missing"] = flag ? "xy" : "😀";
log(second);

const values = Object.values({ only: 1 });
function pair(a, b = 2) { log(a, b); }
pair(...values);
log(Object.is(...values));

function receiver() { return this; }
log(receiver.call(..."x"), receiver.bind(...values)());
