const f = (0, function () {});
let g;
g ||= false || (() => 1);
const { h = (0, () => 2) } = {};
function read(x = true ? class {} : null) { return x.name }
const obj = { cb: false || function () {} };
class View { field = (0, () => 3) }
let tmp = 1;
const assigned = (tmp &&= () => 4);
log(f.name, g.name, h.name, read(), obj.cb.name, new View().field.name, assigned.name);
export default (0, () => 5);
