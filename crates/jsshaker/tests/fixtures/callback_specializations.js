function value(item) { return item.id; }
function read(id) { return value({ id }); }
function install() {
  register(
    () => read(1) + read(2) + read(3) + read(4) + read(5),
    () => read(6) + read(7) + read(8) + read(9)
  );
}
install();

expose(() => {
  const render = item => item.hidden ? fail() : item.id;
  function row(id) {
    const show = () => render({ id });
    register(() => show(), show);
  }
  row(1), row(2), row(3), row(4), row(5), row(6), row(7), row(8), row(9);
});
