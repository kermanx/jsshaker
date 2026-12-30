// @script
var changed = false;
publish(function () { this.changed = true; });
log(changed);
