// @react-jsx
import React from "react";
import { jsx } from "react/jsx-runtime";

function Label({ text = "absent" }) {
  return text;
}

export function labels() {
  Label.defaultProps = { text: "first" };
  const first = React.createElement(Label);
  Label.defaultProps = { text: "second" };
  const second = jsx(Label, {});
  delete Label.defaultProps;
  return [first, second, <Label />];
}

class Counter extends React.Component {
  componentDidMount() { this.props.onMount(); }
  render() { return <b>{this.props.count}</b>; }
}

export function counter(onMount) {
  return <Counter count={2} onMount={onMount} />;
}

class WithDefaults extends React.Component {
  static get defaultProps() { return nextDefaults(); }
}
React.createElement(WithDefaults);
<WithDefaults />;
