function Block() {
  this.width = 0;
}
const Layout = enabled ? Block : false;
function measure(text) {
  const block = new Layout();
  if (!text) return block;
  block.width = 9;
  return block;
}
if (Layout) log(measure(input).width);
