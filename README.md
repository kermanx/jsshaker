# JsShaker

This is an experimental code size optimizer for JavaScript based on [the Oxc parser](https://oxc.rs).

[**Read the paper**](https://kermanx.com/jsshaker/paper.pdf) | [**Try online**](https://kermanx.com/jsshaker) | [**CLI**](https://www.npmjs.com/package/jsshaker) | [**Bundler Plugin**](https://www.npmjs.com/package/rollup-plugin-jsshaker): `pnpm i -D rollup-plugin-jsshaker`

- Up to 25% size reduction on real-world apps (compared to Rollup)
- Supports latest JavaScript features

## Examples

### Constant Folding

<table><tbody><tr><td width="500px"> Input </td><td width="500px"> Output </td></tr><tr>
<td valign="top">

```js
export function f() {
  function g(a) {
    if (a) console.log("effect");
    else return "str";
  }
  let { ["x"]: y = 1 } = { x: g("") ? undefined : g(1) };
  return y;
}
```

</td><td valign="top">

```js
export function f() {
  return 1;
}
```

</td></tr></tbody></table>

### Dead Branch Elimination

<table><tbody><tr><td width="500px"> Input </td><td width="500px"> Output </td></tr><tr>
<td valign="top">

```js
function f(value) {
  if (value) console.log(`${value} is truthy`);
}
f(1);
f(0);

function g(t1, t2) {
  if (t1 && t2) console.log(2);
  else if (t1 || t2) console.log(1);
  else console.log(0);
}
g(true, true);
g(false, false);
```

</td><td valign="top">

```js
function f() {
  {
    console.log("1 is truthy");
  }
}
f();

function g(t1) {
  if (t1 && true) console.log(2);
  else {
    console.log(0);
  }
}
g(true);
g(false);
```

</td></tr></tbody></table>

### Object Property Mangling

<table><tbody><tr><td width="500px"> Input </td><td width="500px"> Output </td></tr><tr>
<td valign="top">

```js
export function main() {
  const obj = {
    foo: v1,
    [t1 ? "bar" : "baz"]: v2,
  };
  const key = t2 ? "foo" : "bar";
  console.log(obj[key]);
}
```

</td><td valign="top">

```js
export function main() {
  const obj = {
    a: v1,
    [t1 ? "b" : "c"]: v2,
  };
  const key = t2 ? "a" : "b";
  console.log(obj[key]);
}
```

</td></tr></tbody></table>

### Class Tree Shaking

<table><tbody><tr><td width="500px"> Input </td><td width="500px"> Output </td></tr><tr>
<td valign="top">

```js
class A {
  method(x) {
    console.log("A", x);
  }
  static static_prop = unknown;
}
class B extends A {
  method(x) {
    console.log("B", x);
  }
  unused() {
    console.log("unused");
  }
}
new B().method(A.static_prop);
```

</td><td valign="top">

```js
class A {
  static a = unknown;
}
class B extends A {
  a(x) {
    console.log("B", x);
  }
}
new B().a(A.a);
```

</td></tr></tbody></table>

### JSX

> `createElement` also works, if it is directly imported from `react`.

<table><tbody><tr><td width="500px"> Input </td><td width="500px"> Output </td></tr><tr>
<td valign="top">

```jsx
function Name({ name, info }) {
  return (
    <span>
      {name}
      {info && <sub> Lots of things never rendered </sub>}
    </span>
  );
}
export function Main() {
  return <Name name={"world"} />;
}
```

</td><td valign="top">

```jsx
function Name() {
  return (
    <span>
      {"world"}
      {}
    </span>
  );
}
export function Main() {
  return <Name />;
}
```

</td></tr></tbody></table>

### React.js

> We also have special handling for some React.js APIs. These include React Context, `createElement`, and the JSX runtime.

<table><tbody><tr><td width="500px"> Input </td><td width="500px"> Output </td></tr><tr>
<td valign="top">

```jsx
import React from "react";
const MyContext = React.createContext("default");
function Inner() {
  const value = React.useContext(MyContext);
  return <div>{value}</div>;
}
export function main() {
  return (
    <MyContext.Provider value="hello">
      <Inner />
    </MyContext.Provider>
  );
}
```

</td><td valign="top">

```jsx
import React from "react";
const MyContext = React.createContext();
function Inner() {
  return <div>{"hello"}</div>;
}
export function main() {
  return (
    <MyContext.Provider>
      <Inner />
    </MyContext.Provider>
  );
}
```

</td></tr></tbody></table>

### Sharing code and strings

In advanced mode, JsShaker can factor distant copies of the same function expression or regular expression into a module-local factory. Each call creates a fresh object, so functions keep separate prototypes and regular expressions keep separate `lastIndex` values. This trades a call at creation time for a smaller bundle.

For two large functions with the same bindings and a few different statements, a factory can also select between the alternatives using the factory index. The returned function checks this index at each point of difference. Its source text and debugging locations can change.

Large ES modules can also reuse distant string literals and property names through local constants. Frequently used object literal keys may become computed keys that read those constants. Run tools that require static keys before this optimization. If an import cycle can call an exported function before module initialization, JsShaker leaves that function and the hoisted functions it may reference out of the string pool.

For large ES modules with similar immediately invoked function expressions in top-level declarations, advanced mode can group the function literals in private constants. Calls and their arguments stay in place. This can improve gzip compression. Uncompressed output can grow, and some functions may stay in memory longer.

Advanced mode can also move similar module-level function declarations closer together and place callback arguments of top-level initializers in private arrays. An argument can also be an object literal with a single method whose key is not computed. The method stays on its own object so that `super` still uses that object’s prototype. Every function stays distinct. Objects may be allocated earlier, and each grouped argument reads a slot in the array.

In large ES modules, advanced mode can store tables with increasing integer keys and repetitive, fixed-width numeric rows by column. A private helper rebuilds the ordinary objects and distinct arrays at module initialization. This adds a loop, temporary storage and ES2018 object spread syntax.

Advanced mode can share keys and unsigned 32-bit values between large dictionaries when corresponding entries hold the same values as byte arrays or hexadecimal strings. A helper reconstructs matching runs in order, using temporary storage and ES2018 object spread during module initialization.

For large arrays of sparse integer-keyed records in module initializers, advanced mode can encode the keys, small integers and references to stable locals in private strings. A helper rebuilds each record and runs any row constructors in order. The decoder adds work and temporary storage at initialization and uses ES2018 object spread.

For adjacent properties containing a dense string-to-integer index and a full or partial inverse, advanced mode can store the strings once. A private helper recreates both objects during module initialization using a loop and ES2018 object spread.

For large ES modules, advanced mode can replace constant returns in a function's final dense integer switch with a private lookup table. The remaining cases run with the original key. This adds a bounds check and a helper call on the lookup path.

Report savings from sharing and data or code layout separately from dead code elimination.

## Comparison

- **Rollup**: Rollup tree-shakes the code in a multi-module context, and it has information about the side effects of the modules. This project does a more fine-grained tree-shaking, and it can be used as a post-processor for Rollup, and is expected to produce smaller code.
- **Closure Compiler**/**swc**: they support both minification and dead code elimination, while this project is focused on tree-shaking (difference below). You can expect a size reduction when using JsShaker on their output, and vice versa.

### What's Tree Shaking?

Here is a simple comparison:

- Minification: Removing whitespace, renaming variables, syntax-level optimizations, etc.
- Dead code elimination: Removing code that is never executed, by using a set of rules, for example, "`if(false) { ... }` can be removed".
- Tree shaking: Removing code that is never executed, by simulating the runtime behavior of the code. For example, "`if (x) { ... }` can only be preserved if `...` is reachable and has side effects".

## Soundiness Statement

This project has been done in the spirit of soundiness. When building practical program analyses, it is often necessary to cut corners. In order to be open about language features that we do not support or support only partially, we are attaching this soundiness statement.

Our analysis does not have a fully sound handling of the following features:

- eval
- implicit conversions (valueOf, toString)
- exceptions and flow related to that
- prototype semantics

We have determined that the unsoundness in our handling of these features has minimal effect on analysis output and the validity of our experimental evaluation. To the best of our knowledge, our analysis has a sound handling of all language features other than those listed above.

This statement has been produced with the Soundiness Statement Generator from http://soundiness.org.
