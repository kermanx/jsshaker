const { ...rest } = { __proto__: null, id: 1 };
if (rest.hasOwnProperty("id")) log(rest.id);
