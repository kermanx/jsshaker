function draw(image, ...rect) {
  if (rect.length <= 4) damage(rect[0], rect[1], image.width, image.height);
  else damage(rect[4], rect[5], rect[2], rect[3]);
}
draw({ width: 40, height: 30 }, 9, 10);
draw(frame, 1, 2, 3, 4, 5, 6, 7, 8);

function copied(...items) { log([...items].length); }
copied(...[1], ...[2], 3);
copied(4);
