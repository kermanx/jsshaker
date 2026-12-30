class Target {
  on(type, fn) {
    if (!this.hasOwnProperty("events")) this.events = {};
    this.events[type] = fn;
  }
}
Target.prototype.on("click", () => log(1));
new Target().events.click();
