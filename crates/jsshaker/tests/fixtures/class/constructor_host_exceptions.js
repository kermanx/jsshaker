class Base {}
observe(() => { new class extends Base { constructor() { super(); return 0 } }() })
observe(run => { new class extends Base { constructor() { if (run) super() } }() })
observe(() => { new class extends null {}() })
new class extends Base { constructor() { return {} } }()
