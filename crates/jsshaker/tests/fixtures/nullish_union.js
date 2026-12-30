const item = missing ? null : { value: 4, unused: 9 };
item?.unused;
try { log(item.value); } catch { log("missing"); }

const { tag } = available ? { tag: 3 } : undefined;
log(tag);

const target = writable ? {} : null;
target.x = 1;
