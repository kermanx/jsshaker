function dispatch(cb) { cb(42, 17); }
function internal(value, unused) { emit(value); }
function external(value, unused) { emit(value); }
dispatch(internal);
dispatch(internal);
dispatch(external);
publish(external);
