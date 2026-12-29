function value(item) { return item.id; }
function read(id) { return value({ id }); }
function install() {
  register(
    () => read(1) + read(2) + read(3) + read(4) + read(5),
    () => read(6) + read(7) + read(8) + read(9)
  );
}
install();
