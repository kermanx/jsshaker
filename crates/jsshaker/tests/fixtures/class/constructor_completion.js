class Base {}
class Missing extends Base { constructor() {} }
class Maybe extends Base { constructor(run) { if (run) super() } }
class Twice extends Base { constructor() { super(); super() } }
class Primitive extends Base { constructor() { super(); return 7 } }
class NullBase extends null { constructor() { log("before"); super() } }

try { new Missing() } catch (e) { log(e.name) }
try { new Maybe(flag) } catch (e) { log(e.name) }
try { new Twice() } catch (e) { log(e.name) }
try { new Primitive() } catch (e) { log(e.name) }
try { new NullBase() } catch (e) { log(e.name) }

class Direct extends Base { constructor() { super() } }
class Replacement extends Base { constructor() { return { x: 42 } } }
try { new Direct(); new Replacement() } catch (e) { log("unexpected") }
log(new Replacement().x)
