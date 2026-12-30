// @script
var Math, undefined = 5;
log(typeof Math, undefined);

var value = 1;
const previous = this.value;
value = 2;
log(previous, value);

function next() { return "old"; }
const root = globalThis;
root.next = () => "new";
log(next());

let local = 3;
root.local = 4;
log(local);
