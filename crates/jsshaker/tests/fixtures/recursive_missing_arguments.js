function pump(n, delay) {
  if (n) pump(n - 1);
  else if (delay) later(delay);
}
pump(3);

function visit(n, callback) {
  if (n) visit(n - 1);
  else if (callback) callback();
}
visit(3);
queue(visit);

function send(n, label = "default") {
  if (n) send(n - 1);
  else log(label);
}
send(3);
send(0, "late");

function Packet(n, data) {
  if (n) new Packet(n - 1);
  else post(data);
}
new Packet(3);
new Packet(0, ...fields);

const parser = {
  read(n, token = next()) { return n ? this.step(n - 1) : [arguments.length, token]; },
  step(n) { return this.read(n); }
};
log(parser.read(4, 17));
