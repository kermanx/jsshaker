const proto = external[flag ? "__proto__" : "owner"];
log(proto === other.__proto__, ({}).before);
install(proto);
log(({ data: 9 }).probe);
