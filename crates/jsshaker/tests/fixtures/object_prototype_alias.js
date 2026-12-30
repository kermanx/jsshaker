const api = { read() { log("read"); }, write() { log("write"); } };
function run() {
  if (api.flag) other();
  api.read();
}
run();
const { prototype } = Object;
Object.defineProperty(prototype, "flag", {
  get() { this.write(); return false; }
});
run();
