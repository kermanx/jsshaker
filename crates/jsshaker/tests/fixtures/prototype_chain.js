const root = ({}).constructor.prototype;
root.ping = () => log("ping");
({}).ping();
