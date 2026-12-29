const viaSequence = (0, function () {});
const viaConditional = false ? 0 : function () {};
const viaAnd = true && (0, function () {});
const viaOr = false || function () {};
const viaNullish = null ?? function () {};
const direct = function () {};
const parenthesized = (function () {});
const arrowSequence = (0, () => 0);
const arrowOr = false || (() => 0);
const flag = true;
const Cls = flag ? class {} : class {};
const classOr = false || class {};
const directArrow = () => 0;
const directClass = class {};

let assigned;
assigned = false || function () {};

const members = {
  sequence: (0, function () {}),
  conditional: false ? 0 : function () {},
  logical: false || function () {},
};

class Fields {
  sequence = (0, function () {});
  conditional = false ? 0 : function () {};
}

console.log(
  viaSequence.name,
  viaConditional.name,
  viaAnd.name,
  viaOr.name,
  viaNullish.name,
  direct.name,
  parenthesized.name,
  arrowSequence.name,
  arrowOr.name,
  Cls.name,
  classOr.name,
  directArrow.name,
  directClass.name,
  assigned.name,
  members.sequence.name,
  members.conditional.name,
  members.logical.name,
  new Fields().sequence.name,
  new Fields().conditional.name,
);
