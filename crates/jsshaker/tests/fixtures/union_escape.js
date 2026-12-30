const send = box => share(box);
const read = box => { log(box.x); share(box); };
(first ? read : send)({ x: 6 });

const inspect = list => { log(list[0]); share(list); };
const erase = list => delete list[0];
(second ? inspect : erase)([7]);
