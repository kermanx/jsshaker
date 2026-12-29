// @smallest
const locale = ref("zh");
function track() {
  return [locale.value, { unused: 1 }.unused];
}
effect(() => {
  track();
  render();
});
