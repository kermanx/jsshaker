// @react-jsx

import React from "react";

function Comp({ unused, used }) {
  if (used) console.log("used");
  if (unused) console.log("unused");
  return <Comp2 unused={unused} used={used} />;
}

function Comp2({ unused, used }) {
  if (used) console.log("used");
  if (unused) console.log("unused");
  return <Comp2 unused={unused} used={used} />;
}

export function Main() {
  return <Comp />;
}

// Different closures share this JSX site. None receives an unused prop.
function wrapper(Comp) {
  return function Wrapped({ unused }) {
    if (unused) console.log("unreachable");
    return <Comp />;
  };
}

const C1 = wrapper(() => <div />);
const C2 = wrapper(() => <C1 />);
const C3 = wrapper(() => <C2 />);

export function App() {
  return <C3 />;
}

const Forwarded = React.forwardRef(() => <Forwarded />);

export function WithRef() {
  return <Forwarded />;
}

function makeA() {
  return () => {
    const B = makeB();
    return <B />;
  };
}

function makeB() {
  return () => {
    const A = makeA();
    return <A />;
  };
}

const A = makeA();
export function FreshClosures() {
  return <A />;
}
