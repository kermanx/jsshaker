function nested(key, { [key]: { value = log("nested") } = {} } = {}) {}
nested("missing");

function assign(key) {
  let value;
  ({ [key]: value = log("assigned") } = {});
}
assign("missing");
