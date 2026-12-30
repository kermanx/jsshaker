// @script
var value = 1;
const previous = this.value;
value = 2;
log(previous, value);

function next() { return "old"; }
const root = globalThis;
root.next = () => "new";
log(next());
