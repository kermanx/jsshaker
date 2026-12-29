// @react-jsx

import React from "react";
import { jsx as runtime } from "react/jsx-runtime";

function Render({ children }) {
  return typeof children === "function" ? children() : null;
}

function Numeric({ children }) {
  return typeof children === "number" ? children + 1 : "wrong type";
}

function Pair({ children }) {
  return <div>{children[0]}{children[1]}</div>;
}

export function create() {
  const config = { children: () => "config" };
  return [
    React.createElement(Render, config, () => "single"),
    React.createElement(Render, config),
    React.createElement(Numeric, null, 3),
    React.createElement(Pair, null, 1, 2),
  ];
}

export function jsx() {
  return [
    <Render>
      {() => "single"}
    </Render>,
    <Render children={() => "config"}>{/* empty */}</Render>,
    <Render children={() => "config"} />,
    <Numeric>{3}</Numeric>,
    <Pair>{1}{2}</Pair>,
  ];
}

function First({ children }) {
  return children[0];
}

function Second({ children }) {
  return children[1];
}

export function partial(value) {
  const ignored = () => 42;
  return [
    React.createElement(First, null, value, 2),
    React.createElement("b", void 0, value),
    <Second>{ignored}{value}{sideEffect()}</Second>,
  ];
}

export function keyed(id, ref) {
  return [
    React.createElement(First, { key: id, ref }, "A", "B"),
    <First key={id}>{"A"}{"B"}</First>,
    runtime(Second, { children: ["A", "B"] }, id),
  ];
}
