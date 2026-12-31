let observed;
const Widget = class { static field = (observed = this.name); };
record(observed);

({ Component: (class { static { record(this.name); } }), unused: () => dead() });

function initialize({ Fallback = class { static { record(this.name); } } } = {}) {}
initialize();
