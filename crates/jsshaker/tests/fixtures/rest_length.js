function collect(head, ...tail) { log(tail.length, tail[0]); }
collect(1, "x", "y");
collect(2);

function copied(...items) { log([...items].length); }
copied(...[1, 2], 3);
copied(4);
