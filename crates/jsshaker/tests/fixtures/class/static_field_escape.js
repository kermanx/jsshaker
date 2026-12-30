class Service {
  static factory = register({ type: Service });
  static provider = 1;
}

class Registry {
  static { expose(this); }
  static ["entry"] = () => 2;
}
