const bound = (() => 1).bind(null);
try { bound.arguments = 1; } catch (e) { log(e.name); }
function task(x) {}
try { task.length = 0; } catch (e) { log(e.name); }
try { task.name = "other"; } catch (e) { log(e.name); }
