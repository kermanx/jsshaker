// @react-jsx
function run(fn, local) { return [fn(1), local(2)]; }
function send(fn) { expose(fn); }
const use = flag ? run : send;
log(use(x => x, x => x + 1));

function Box(fn) { this.value = fn(4); }
const Type = other ? send : Box;
log(new Type(x => x + 1));

const View = visible
  ? ({ show, extra }) => <b>{show(1)}{extra(2)}</b>
  : ({ show }) => { expose(show); return null; };
mount(<View show={x => x} extra={x => x + 1} />);
