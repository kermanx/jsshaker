function methods(key) {
  class C {
    [(mark(), key)]() {}
    visible = 1;
  }
  log(Object.keys(new C()));
}
methods("method");

function fields(instance, shared) {
  class C {
    [instance] = init();
    static [shared] = setup();
  }
  new C();
}
fields("prop", "staticProp");
