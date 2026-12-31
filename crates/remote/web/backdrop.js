// The background drawn from a cover: a few blurred pixels, made once for each track, so that
// nothing is blurred while things move. Dark enough for white text on any cover.
import { EASE, calm, h, sized } from './dom.js';

const GRID = 28;
const SIZE = 200;
const drawn = new Map();

const luminance = (r, g, b) => (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
const parse = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));

function load(url) {
  return new Promise((resolve, reject) => {
    const img = new Image();
    // Deezer's CDN lets its pictures be read.
    img.crossOrigin = 'anonymous';
    img.onload = () => resolve(img);
    img.onerror = reject;
    img.src = url;
  });
}

/** A box blur, along rows (`step` 1) or columns (`step` GRID) of `from`, into `to`. */
function smear(from, to, step, radius) {
  const across = step === 1 ? GRID : 1;
  for (let line = 0; line < GRID; line++) {
    for (let i = 0; i < GRID; i++) {
      for (let c = 0; c < 3; c++) {
        let sum = 0;
        for (let d = -radius; d <= radius; d++) {
          const at = Math.min(GRID - 1, Math.max(0, i + d));
          sum += from[(line * across + at * step) * 3 + c];
        }
        to[(line * across + i * step) * 3 + c] = sum / (2 * radius + 1);
      }
    }
  }
}

/**
 * Blurs, warms up and darkens the pixels of a cover. With an `accent`, it colours them a little,
 * and lights up the darkest covers.
 */
function tone(pixels, accent) {
  let a = new Float32Array(GRID * GRID * 3);
  let b = new Float32Array(a.length);
  for (let i = 0; i < GRID * GRID; i++) for (let c = 0; c < 3; c++) a[i * 3 + c] = pixels[i * 4 + c];
  for (let pass = 0; pass < 3; pass++) { smear(a, b, 1, 3); smear(b, a, GRID, 3); }
  const [ar, ag, ab] = parse(accent ?? '#000000');
  const share = accent ? 0.34 : 0;
  const lightest = Math.max(luminance(ar, ag, ab) * 255, 1);
  let mean = 0;
  for (let i = 0; i < a.length; i += 3) mean += luminance(a[i], a[i + 1], a[i + 2]);
  mean /= GRID * GRID;
  // Brought to the same darkness, whatever the cover; a black one gets some of the accent.
  const gain = Math.min(1.25, 0.25 / Math.max(mean, 0.01));
  const glow = Math.max(0, 0.16 - mean) * 1.6;
  const image = new ImageData(GRID, GRID);
  for (let i = 0; i < GRID * GRID; i++) {
    let [r, g, bl] = [a[i * 3], a[i * 3 + 1], a[i * 3 + 2]];
    const grey = luminance(r, g, bl) * 255;
    // Some of the accent everywhere, as light as the pixel: a yellow, darkened, turns to mud.
    const tint = Math.min(grey / lightest, 1.6);
    [r, g, bl] = [r + (ar * tint - r) * share, g + (ag * tint - g) * share, bl + (ab * tint - bl) * share];
    [r, g, bl] = [r, g, bl].map((x) => Math.max(0, grey + (x - grey) * 1.4) * gain);
    const light = 1 - Math.floor(i / GRID) / GRID;
    [r, g, bl] = [r + ar * glow * light, g + ag * glow * light, bl + ab * glow * light];
    // White text needs 4.5:1, small print included.
    const over = luminance(r, g, bl) / 0.34;
    if (over > 1) [r, g, bl] = [r / over, g / over, bl / over];
    image.data.set([r, g, bl, 255], i * 4);
  }
  return image;
}

function paint(image) {
  const small = h('canvas', { width: GRID, height: GRID });
  small.getContext('2d').putImageData(image, 0, 0);
  const canvas = h('canvas', { width: SIZE, height: SIZE });
  const context = canvas.getContext('2d');
  context.imageSmoothingQuality = 'high';
  context.drawImage(small, 0, 0, SIZE, SIZE);
  // A little grain: dark gradients show their steps on many screens.
  const grain = context.getImageData(0, 0, SIZE, SIZE);
  for (let i = 0; i < grain.data.length; i += 4) {
    const noise = (Math.random() - 0.5) * 2.4;
    for (let c = 0; c < 3; c++) grain.data[i + c] += noise;
  }
  context.putImageData(grain, 0, 0);
  return canvas;
}

/** Without a cover: the accent, from light to dark. */
function plain(accent = '#FF4F1F') {
  const canvas = h('canvas', { width: GRID, height: GRID });
  const context = canvas.getContext('2d');
  const fill = context.createLinearGradient(0, 0, GRID, GRID);
  fill.addColorStop(0, accent);
  fill.addColorStop(1, '#241F2E');
  context.fillStyle = fill;
  context.fillRect(0, 0, GRID, GRID);
  return context.getImageData(0, 0, GRID, GRID).data;
}

/** The background for the cover at `url`, as a canvas that is never put in the page itself. */
function draw(url, accent) {
  const key = `${url} ${accent}`;
  if (!drawn.has(key)) {
    if (drawn.size > 40) drawn.delete(drawn.keys().next().value);
    const read = async () => {
      const img = await load(sized(url, 160));
      const canvas = h('canvas', { width: GRID, height: GRID });
      const context = canvas.getContext('2d', { willReadFrequently: true });
      context.drawImage(img, 0, 0, GRID, GRID);
      return context.getImageData(0, 0, GRID, GRID).data;
    };
    const pixels = url ? read().catch(() => { drawn.delete(key); return plain(accent ?? undefined); }) : Promise.resolve(plain(accent ?? undefined));
    drawn.set(key, pixels.then((data) => paint(tone(data, accent))));
  }
  return drawn.get(key);
}

/** Shows the background of the cover at `url` in each of `places`, over the last one. */
export async function show(url, accent, ...places) {
  const wanted = String(url);
  for (const place of places) place.dataset.wanted = wanted;
  const picture = await draw(url, accent);
  for (const place of places) {
    // Another track came meanwhile.
    if (place.dataset.wanted !== wanted || place.dataset.shown === wanted) continue;
    place.dataset.shown = wanted;
    const canvas = h('canvas', { width: SIZE, height: SIZE });
    canvas.getContext('2d').drawImage(picture, 0, 0);
    place.append(canvas);
    const settled = () => { while (place.firstChild !== canvas && canvas.parentNode === place) place.firstChild.remove(); };
    if (calm() || place.childElementCount === 1) settled();
    else canvas.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 650, easing: EASE }).onfinish = settled;
  }
}
