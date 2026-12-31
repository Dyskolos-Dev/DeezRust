// Small tools to build the page and to follow the finger.
import { t } from './texts.js';

const SVG = 'http://www.w3.org/2000/svg';
const calmly = matchMedia('(prefers-reduced-motion: reduce)');
/** The person asked their phone for less motion. */
export const calm = () => calmly.matches;
/** Fast at first, then settling: how things of some weight stop. */
export const EASE = 'cubic-bezier(.32,.72,0,1)';

export const $ = (selector, root = document) => root.querySelector(selector);

/**
 * An element. `props`: `class`, `text`, `on*` handlers, properties, and any attribute.
 * Text always goes in as text: titles come from the internet.
 */
export function h(tag, props = {}, ...children) {
  const el = document.createElement(tag);
  // Otherwise, in a form, the first one is what the Enter key presses.
  if (tag === 'button') el.type = 'button';
  for (const [name, value] of Object.entries(props)) {
    if (value === undefined || value === null || value === false) continue;
    if (name === 'class') el.className = value;
    else if (name === 'text') el.textContent = value;
    else if (name.startsWith('on')) el.addEventListener(name.slice(2), value);
    else el.setAttribute(name, value === true ? '' : value);
  }
  el.append(...children.flat().filter((child) => child !== null && child !== undefined && child !== false));
  return el;
}

/** An icon of the sprite in index.html. */
export function icon(name, className = '') {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('class', `icon ${className}`);
  svg.setAttribute('aria-hidden', 'true');
  const use = document.createElementNS(SVG, 'use');
  use.setAttribute('href', `#i-${name}`);
  svg.append(use);
  return svg;
}

export function setIcon(button, name) {
  $('use', button).setAttribute('href', `#i-${name}`);
}

export function iconButton(name, label, onclick, className = '') {
  return h('button', { class: `icon-button ${className}`, 'aria-label': label, onclick }, icon(name));
}

/** Deezer cuts its pictures to any size. */
export const sized = (url, size) => url?.replace(/\/\d+x\d+-/, `/${size}x${size}-`) ?? null;

/** Addresses that did load: shown again at once, without a fade. */
const seen = new Set();

/** A picture, with a quiet drawing in its place until it loads, or if it does not. */
export function art(url, size, { round = false, glyph = 'music', eager = false } = {}) {
  const el = h('div', { class: `art${round ? ' round' : ''}` }, icon(glyph));
  const src = sized(url, size);
  if (!src) return el;
  const img = h('img', { alt: '', draggable: 'false', decoding: 'async', loading: eager ? 'eager' : 'lazy' });
  if (seen.has(src)) img.className = 'on instant';
  img.addEventListener('load', () => { seen.add(src); img.classList.add('on'); });
  img.addEventListener('error', () => img.remove());
  img.src = src;
  el.append(img);
  return el;
}

export const clock = (ms) => {
  const secs = Math.max(0, Math.floor(ms / 1000));
  const [hours, minutes] = [Math.floor(secs / 3600), Math.floor(secs / 60) % 60];
  const tail = String(secs % 60).padStart(2, '0');
  return hours ? `${hours}:${String(minutes).padStart(2, '0')}:${tail}` : `${minutes}:${tail}`;
};

/** A small knock under the finger, where phones can. */
export const knock = () => { if (!calm()) navigator.vibrate?.(7); };

/**
 * Follows a finger on `el`. `begin(axis, event, start)` says whether this move is ours, once its
 * direction is known; then come `move({y, dx, dy, vx, vy})` and `end(...)`, in pixels and pixels per
 * millisecond. `end` gets `cancelled` when the phone took the finger away from us.
 */
export function follow(el, { begin, move, end }) {
  let start = null;
  let ours = false;
  let last = [];
  const measure = (event) => {
    const now = event.timeStamp;
    last.push([now, event.clientX, event.clientY]);
    while (last.length > 2 && now - last[0][0] > 90) last.shift();
    const [t0, x0, y0] = last[0];
    const time = Math.max(now - t0, 1);
    return {
      y: event.clientY, dx: event.clientX - start.x, dy: event.clientY - start.y,
      vx: (event.clientX - x0) / time, vy: (event.clientY - y0) / time,
    };
  };
  el.addEventListener('pointerdown', (event) => {
    if (!event.isPrimary || event.button !== 0) return;
    // The end of the one before was lost: this is the only finger there is.
    if (start && ours) end({ y: start.y, dx: 0, dy: 0, vx: 0, vy: 0, cancelled: true });
    start = { x: event.clientX, y: event.clientY, id: event.pointerId, target: event.target };
    ours = false;
    last = [];
    measure(event);
  });
  el.addEventListener('pointermove', (event) => {
    if (event.pointerId !== start?.id) return;
    const at = measure(event);
    if (!ours) {
      if (Math.hypot(at.dx, at.dy) < 8) return;
      const axis = Math.abs(at.dx) > Math.abs(at.dy) ? 'x' : 'y';
      if (!begin(axis, at, start)) { start = null; return; }
      ours = true;
      el.setPointerCapture(event.pointerId);
      // From here on, without a jump.
      start.x = event.clientX;
      start.y = event.clientY;
      return;
    }
    move(at);
  });
  const over = (event) => {
    if (event.pointerId !== start?.id) return;
    const at = measure(event);
    start = null;
    if (!ours) return;
    ours = false;
    // The end of a move is not a tap.
    const stop = (click) => { click.stopPropagation(); click.preventDefault(); };
    el.addEventListener('click', stop, { capture: true, once: true });
    setTimeout(() => el.removeEventListener('click', stop, { capture: true }), 60);
    end(event.type === 'pointercancel' ? { ...at, vx: 0, vy: 0, cancelled: true } : at);
  };
  el.addEventListener('pointerup', over);
  el.addEventListener('pointercancel', over);
}

/** How long to finish a move of `distance` pixels started at `speed`: as fast as the finger. */
export const settle = (distance, speed) => Math.round(Math.min(460, Math.max(220, Math.abs(distance) / Math.max(Math.abs(speed), 0.9) * 1.6)));

/**
 * A panel that comes from the bottom and follows the finger back down. `progress(shown, time)`
 * moves what goes with it: `shown` from 0 to 1, in `time` milliseconds.
 */
export function drawer(el, { progress = () => {}, opened = () => {}, closed = () => {} } = {}) {
  let isOpen = false;
  let height = 1;
  let timer = 0;
  const place = (shown, time) => {
    el.style.transition = time ? `transform ${time}ms ${EASE}` : 'none';
    el.style.transform = `translate3d(0, ${(1 - shown) * 100}%, 0)`;
    progress(shown, time);
  };
  const rest = (open, time) => {
    clearTimeout(timer);
    el.classList.remove('rested');
    if (calm()) time = 0;
    place(open ? 1 : 0, time);
    timer = setTimeout(() => {
      if (open) return el.classList.add('rested');
      el.hidden = true;
      closed();
    }, time);
  };
  const show = () => {
    clearTimeout(timer);
    if (el.hidden) {
      el.hidden = false;
      place(0, 0);
    }
    height = el.offsetHeight || 1;
  };
  const self = {
    get isOpen() { return isOpen; },
    open(time = 460) {
      show();
      isOpen = true;
      rest(true, time);
      opened();
    },
    close(time = 380) {
      if (!isOpen && el.hidden) return;
      isOpen = false;
      rest(false, time);
    },
    /** Pulled by `dy` pixels from where it rests. */
    pull(dy) {
      show();
      el.classList.remove('rested');
      const from = isOpen ? 1 : 0;
      const shown = from - dy / height;
      // Beyond the top, it resists.
      place(shown > 1 ? 1 + (shown - 1) * 0.12 : Math.max(shown, 0), 0);
    },
    /** Let go: true when it ends up open. */
    release(dy, vy) {
      const shown = Math.min(Math.max((isOpen ? 1 : 0) - dy / height, 0), 1);
      const open = Math.abs(vy) > 0.45 ? vy < 0 : shown > 0.6;
      const time = settle((open ? 1 - shown : shown) * height, vy);
      if (open) self.open(time);
      else { isOpen = true; self.close(time); }
      return open;
    },
  };
  el.hidden = true;
  return self;
}

/** A line of news above the player. */
export function toast(text, name = 'check') {
  const place = $('#toasts');
  const el = h('div', { class: 'toast' }, icon(name), h('span', { text }));
  place.replaceChildren(el);
  setTimeout(() => el.classList.add('out'), 2200);
  setTimeout(() => el.remove(), 2600);
}

/** Slides `el` from its offset to its place. */
export function glide(el, from, { time = 380, to = 'none', opacity } = {}) {
  if (calm()) return;
  const frames = [{ transform: from }, { transform: to }];
  if (opacity !== undefined) { frames[0].opacity = opacity; frames[1].opacity = 1; }
  return el.animate(frames, { duration: time, easing: EASE });
}

/** A message in the middle of a screen, with something to do about it. */
export function notice(name, title, text, action) {
  return h('div', { class: 'notice' },
    h('div', { class: 'notice-icon' }, icon(name)),
    h('h2', { text: title }), text && h('p', { text }),
    action && h('button', { class: 'pill', onclick: action.run }, action.icon && icon(action.icon, action.icon === 'play' ? 'solid' : ''), h('span', { text: action.text })));
}

export const failed = (why, retry) => notice('alert', t('failed'), why || t('failedText'), { text: t('retry'), icon: 'retry', run: retry });
