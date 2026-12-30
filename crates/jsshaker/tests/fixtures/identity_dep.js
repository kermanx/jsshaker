const data = { tag: "keep", hidden: "drop" };
const key = flag ? data : "tag";
log(key === input, data.tag);

function fn() {}
fn.valueOf = () => { log("convert"); return 1; };
log(fn == 1);
