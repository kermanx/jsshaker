// @react-jsx
import React from "react";
import { jsx } from "react/jsx-runtime";

function Probe(props) {
  return [typeof props.ref, Object.hasOwn(props, "ref"), Object.hasOwn(props, "key")];
}

const Input = React.forwardRef((props, ref) => <input ref={ref} />);
export function inspect(id, ref) {
  return [
    jsx(Probe, { ref: () => {} }, id),
    typeof Input,
    typeof Input.render,
    <Input ref={ref} />,
  ];
}
