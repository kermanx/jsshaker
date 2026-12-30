const plain = { extra() { log("retained"); } };
const bare = Object.create(null);
if (choice) install(Object.getPrototypeOf({}));
else alias({}.__proto__);
log(plain.flag, bare.flag);
plain.value = effect();
