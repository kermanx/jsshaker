function refresh(node) {
  if (!node.child) return;
  dirty(node.child);
}
function dirty(node) { return refresh(node) || node.changed; }
subscribe(node => refresh(node), node => dirty(node));

const load = async () => {};
function* stream() {}
function choose(flag) { if (flag) return 1; }
expose({ load, stream, choose, check: flag => load() && stream() && choose(flag) });
