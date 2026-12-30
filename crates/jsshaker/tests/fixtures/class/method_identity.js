class Pair {
  left() { unused(); }
  right() {}
  static make() {}
  static ["other"]() {}
}
log(Pair.prototype.left === Pair.prototype.right, Pair.make === Pair.other);

class Named {
  ["constructor"]() { return 1; }
}
log(Named !== Named.prototype.constructor, new Named().constructor());
