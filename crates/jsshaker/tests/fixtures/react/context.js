// @react-jsx

import React from 'react';

export function case_provided() {
  const MyContext = React.createContext("default");

  function Inner() {
    const value = React.useContext(MyContext);
    return <div>{value}</div>;
  }

  return function main() {
    return (
      <MyContext.Provider value="hello">
        <MyContext.Provider value="world">
          <Inner />
        </MyContext.Provider>
      </MyContext.Provider>
    );
  }
}

export function case_not_provided() {
  const MyContext1 = React.createContext("default-1");
  const MyContext2 = React.createContext("default-2");

  function Inner() {
    const value = React.useContext(MyContext2);
    return <div>{value}</div>;
  }

  return function main() {
    return (
      <MyContext1.Provider value="hello">
        <Inner />
      </MyContext1.Provider>
    );
  }
}

export function case_consumed() {
  const MyContext = React.createContext("default");

  function Inner() {
    const value = React.useContext(MyContext);
    return <div>{value}</div>;
  }

  lostTrack(Inner);

  return function main() {
    return (
      <MyContext.Provider value="hello">
        <UnknownComponent />
      </MyContext.Provider>
    );
  }
}

export function case_consumer() {
  const C = React.createContext("fallback");
  return [
    <C.Provider value="provided">
      <C.Consumer>{value => <b>{value}</b>}</C.Consumer>
    </C.Provider>,
    typeof C.Provider,
    typeof C.Consumer,
    C === C.Provider,
    typeof C.$$typeof,
  ];
}
