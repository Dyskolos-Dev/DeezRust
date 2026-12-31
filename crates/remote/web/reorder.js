// A row of a list, moved with the finger: it lifts, the others make room, the list scrolls.
import { $, EASE, calm, knock } from './dom.js';

/** From this far of the edges of what is seen, the list scrolls: faster and faster. */
const EDGE = 84;
/** Pixels per millisecond, at the edge, once it has scrolled for `WARM` ms: a row that is only
 * let go near an edge does not go far. */
const FASTEST = 0.95;
const WARM = 900;
const DROP = 220;

let lifted = false;

/** A row is off its place: the list must wait before it is drawn again. */
export const isLifted = () => lifted;

/**
 * Lifts `el`, one of the equally high children of a list, `y` being where the finger is. Null when
 * there is nowhere to go; otherwise `move(y)` then `drop(cancelled)`. `dropped(row)` comes once it
 * rests: `row` is the one that is now above it, null for the top of the list, undefined when it is
 * where it was. The rows are left where they are seen until `release()`.
 */
export function lift(el, y, { asked, dropped }) {
  const items = [...el.parentElement.children];
  if (lifted || items.length < 2) return null;
  lifted = true;
  const scroll = el.closest('.scroll');
  const bar = $('.bar', scroll.parentElement);
  const height = el.offsetHeight;
  const from = items.indexOf(el);
  const last = items.length - 1;
  const start = { y, scroll: scroll.scrollTop };
  const frame = scroll.getBoundingClientRect();
  // What is seen, between the bar and the mini-player.
  const top = frame.top + bar.offsetHeight;
  const bottom = frame.bottom - parseFloat(getComputedStyle(scroll).paddingBottom) + 24;
  let finger = y;
  let slot = from;
  let turn = 0;
  let since = 0;
  let then = performance.now();
  el.classList.add('lifted');
  knock();

  const shift = (item, by, time = 240) => {
    item.style.transition = time && !calm() ? `transform ${time}ms ${EASE}` : 'none';
    item.style.transform = by ? `translateY(${by}px)` : '';
  };
  const wanted = () => finger - start.y + scroll.scrollTop - start.scroll;
  const place = () => {
    const offset = Math.min(Math.max(wanted(), -from * height - 10), (last - from) * height + 10);
    shift(el, offset, 0);
    const next = Math.min(Math.max(from + Math.round(offset / height), 0), last);
    if (next === slot) return;
    const shiftOf = (i, at) => (i > from && i <= at ? -height : i < from && i >= at ? height : 0);
    for (let i = Math.min(slot, next); i <= Math.max(slot, next); i += 1) {
      if (i !== from && shiftOf(i, slot) !== shiftOf(i, next)) shift(items[i], shiftOf(i, next));
    }
    slot = next;
  };
  const scrollOn = (now) => {
    turn = requestAnimationFrame(scrollOn);
    const time = Math.min(now - then, 50);
    then = now;
    const up = top + EDGE - finger;
    const down = finger - (bottom - EDGE);
    // Only the way the finger goes: a row may be taken near an edge.
    let speed = 0;
    if (up > 0 && finger < start.y - 4 && wanted() > -from * height) speed = -up;
    else if (down > 0 && finger > start.y + 4 && wanted() < (last - from) * height) speed = down;
    if (!speed) { since = 0; return; }
    since += time;
    const share = Math.min(Math.abs(speed) / EDGE, 1) * Math.min(0.35 + since / WARM, 1);
    // Whole pixels: some browsers keep no others.
    scroll.scrollTop += Math.sign(speed) * Math.max(1, Math.round(share * share * FASTEST * time));
    place();
  };
  turn = requestAnimationFrame(scrollOn);

  return {
    move(to) { finger = to; place(); },
    drop(cancelled) {
      cancelAnimationFrame(turn);
      if (cancelled) {
        slot = from;
        items.forEach((item) => { if (item !== el && item.style.transform) shift(item, 0); });
      }
      shift(el, (slot - from) * height, DROP);
      const others = items.filter((item) => item !== el);
      const above = slot === from ? undefined : others[slot - 1] ?? null;
      if (above !== undefined) asked(above);
      setTimeout(() => {
        el.classList.remove('lifted');
        lifted = false;
        dropped(above);
      }, calm() ? 0 : DROP + 20);
    },
  };
}

/** Puts the rows back in the hands of the page. */
export function release(rows) {
  for (const row of rows) {
    if (row.style.transform) row.style.transition = row.style.transform = '';
  }
}
