// The accent of DeezRust, made to be read on this page.
const parse = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const linear = (c) => (c <= 10 ? c / 3294 : ((c / 255 + 0.055) / 1.055) ** 2.4);
const luminance = (rgb) => rgb.reduce((sum, c, i) => sum + linear(c) * [0.2126, 0.7152, 0.0722][i], 0);
const mix = (a, b, share) => a.map((c, i) => Math.round(c + (b[i] - c) * share));

/** The accent, lightened until it reads at `ratio` on a ground of luminance `ground`. */
function legible(rgb, ground, ratio) {
  for (let share = 0; share <= 1; share += 0.05) {
    const lighter = mix(rgb, [255, 255, 255], share);
    if ((luminance(lighter) + 0.05) / (ground + 0.05) >= ratio) return lighter;
  }
  return [255, 255, 255];
}

/** The one the page is painted with, as #RRGGBB. */
export let accent = '';

/** Paints the page with `wanted`, a colour as #RRGGBB, or with DeezRust's own. */
export function paint(wanted) {
  wanted ??= '#FF4F1F';
  if (wanted === accent) return;
  accent = wanted;
  const rgb = parse(wanted);
  const fill = legible(rgb, 0.006, 3);
  const { style } = document.documentElement;
  style.setProperty('--accent', `rgb(${fill})`);
  // On the backdrops as well, which are lighter than the app.
  style.setProperty('--accent-text', `rgb(${legible(rgb, 0.035, 4.5)})`);
  style.setProperty('--on-accent', luminance(fill) > 0.28 ? '#100E14' : '#fff');
}
