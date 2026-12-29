const fields = {};
if (early) fields.ready = 1;
fields.middle = 2;
if (late) fields.ready = 3;
log(Object.values(fields), fields.ready);

const publicFields = {};
if (early) publicFields.ready = 1;
if (late) publicFields.ready = 2;
log(publicFields);
