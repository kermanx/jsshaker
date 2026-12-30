if (1 instanceof {
  [Symbol.hasInstance](value) {
    console.log(value);
    return true;
  },
}) console.log('yes');

({ token: 1 }) instanceof {
  get [Symbol.hasInstance]() {
    console.log('getter');
    return (value) => {
      console.log(value.token);
      return true;
    };
  },
};
