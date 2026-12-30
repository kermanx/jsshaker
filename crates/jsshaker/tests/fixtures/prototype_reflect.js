const lookup = Reflect.getPrototypeOf;
install(lookup({}));
log(({}).flag ?? "missing");
lookup(1);
