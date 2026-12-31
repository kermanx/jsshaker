function f() {}
const proto = Array.from.constructor.prototype;
proto.extra = 1;
log(f.extra);
Array.from.__proto__.call = () => 9;
log(f.call(null));
