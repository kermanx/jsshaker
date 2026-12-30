register(value => { active = value; changed(); });
let active = false;
register(() => { if (active) run(); });

function set() { count = 1; }
try { set(); } catch (error) { log(error.name); }
let count = 0;
set();
log(count);

(function (a = expose(arguments), b = register(() => { x = 2; done(); }), x = 0) {})();
