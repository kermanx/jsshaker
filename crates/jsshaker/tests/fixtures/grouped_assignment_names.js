let arrow, type, fn, plain;
(arrow) = () => 0;
((type)) ??= class {};
({ f: (fn) = function () {}, plain = (() => 1) } = input);
log(arrow.name, type.name, fn.name, plain.name);
