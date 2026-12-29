// @script
function receiver() { return this === globalThis; }
function boxed() { return typeof this; }
function strict() { "use strict"; return this === null; }
log(receiver(), receiver.call(null), boxed.apply(1, []), strict.call(null));
