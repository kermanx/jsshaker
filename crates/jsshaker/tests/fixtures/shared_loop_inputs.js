function register({ names, ready, count, items }) {
  for (let i = 0; i < names.length; i++) save(names[i]);
  while (ready) { start(); break; }
  let j = 0;
  do tick(j); while (++j < count);
  for (const item of items) send(item);
}

register({ names: [], ready: false, count: 1, items: [] });
register({ names: ["x"], ready: true, count: 2, items: [3, 4] });
