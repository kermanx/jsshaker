function read(value) { return value; }
external.api = { get: () => read(1), read };

function send(value) { notify(value); }
const source = { input: value => send(value), send };
for (const key in source) register(key, source[key]);

function enabled(value = true) { return value; }
external.callbacks = [() => enabled(), enabled];

function choose(value) { return value && value.name; }
subscribe(() => choose(null), choose);
