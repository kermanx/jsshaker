// @react-jsx
import { memo, useMemo } from "react";

function Row({ active }) {
  const initial = useMemo(() => active, []);
  return initial ? "on" : "off";
}

export function List() {
  return [<Row active={true} />, <Row active={false} />];
}

const Badge = memo(({ text }) => text, (a, b) => a.id === b.id);
export function Panel({ id, text }) {
  return [typeof Badge, <Badge id={id} text={text} />];
}
