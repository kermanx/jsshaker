function hook() {}
const label = item => item.hidden ? fail() : item.id;
const cell = item => "[" + label(item) + "]";
const row = item => cell(item) + "\n";
function list(data) { for (let id = 0; id < data.length; id++) log(row({ id })); }
const publish = () => expose(hook);
const left = length => { publish(); list({ length }); };
const right = length => { hook(); list({ length }); };
expose(n => (flag ? left : right)(n), publish);
