// @no-branch-folding
let fn, obj, key;
(log(1), fn)?.();
(log(2), obj)?.[key].x;

const maybe = flag ? () => {} : null;
maybe?.(log(3));
