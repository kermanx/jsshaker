// @react-jsx

import React from "react";

function Recursive({ used }) {
  if (used) console.log(used);
  return <Recursive used={used} />;
}

export const main = () => <Recursive />;

function wrapper(Comp) {
  return function Wrapped({ unused }) {
    if (unused) console.log("unreachable");
    return <Comp />;
  };
}

const C1 = wrapper(() => <div />);
const C2 = wrapper(() => <C1 />);
const C3 = wrapper(() => <C2 />);

export const app = () => <C3 />;

const Forwarded = React.forwardRef(() => <Forwarded />);
export const withRef = () => <Forwarded />;

function makeA() {
  const B = () => {
    const A = makeA();
    return <A />;
  };
  return () => <B />;
}

const A = makeA();
export const fresh = () => <A />;
