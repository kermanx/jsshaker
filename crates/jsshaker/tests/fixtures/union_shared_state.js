let count = 0;
function helper(value) { return value + 1; }
function send() { expose(helper); }
function use() { log(++count, helper(1)); }
(flag ? use : send)();
log(count);

let active = false;
const state = { count: 0, limit: 4 };
function render() { log(state.count, state.limit); }
function transfer() { if (active) state.count = 1; }
function update() { active = true; }
(first ? render : second ? transfer : update)();
log(active, state.count);
