// @script
var changed = false;
const before = changed;
publish(function () { this.changed = true; });
log(before, changed);
