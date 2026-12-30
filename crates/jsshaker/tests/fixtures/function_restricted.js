// @script
function strict() { "use strict"; }
try { strict.caller; } catch (e) { log(e.name); }
try { Object.keys.arguments; } catch (e) { log(e.name); }

function pair(a, b) {}
pair.length = 8;
log(pair.length);
