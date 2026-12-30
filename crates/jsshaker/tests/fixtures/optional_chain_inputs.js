function listen(callback, target, event) {
  on(event, () => {
    callback?.();
    target?.[key()];
  });
}
listen(undefined, element, "leave");
listen(handler, null, "enter");
