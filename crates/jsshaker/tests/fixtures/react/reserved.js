// @react-jsx
import React from "react";
import { jsx } from "react/jsx-runtime";

function Probe(props) {
  return [
    typeof props.ref === "function" ? props.ref() : "hidden",
    Object.hasOwn(props, "ref"),
    Object.hasOwn(props, "key") ? "warning" : "stripped",
    Object.hasOwn({ ...props }, "key"),
  ];
}

const Input = React.forwardRef((props, ref) => <input ref={ref} />);
export function inspect(id, ref) {
  return [
    jsx(Probe, { ref: () => "passed" }, id),
    typeof Input,
    typeof Input.render,
    <Input ref={ref} />,
  ];
}
