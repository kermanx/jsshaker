function Row(size) { this.width = size; }
const row = Array.of.call(Row, 1, 2);
log(row.width, row.length);

function Output() {
  return { set length(size) { log(size); } };
}
Array.from.call(Output, { 0: "first", length: 1 });
