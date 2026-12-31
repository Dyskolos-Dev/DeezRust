// The player: the sheet over the app, its mini version, and the covers that slide.
import { show } from './backdrop.js';
import { $, EASE, art, calm, clock, drawer, follow, glide, h, icon, iconButton, knock, setIcon, settle } from './dom.js';
import { computer } from './link.js';
import { actions, entry, get, getPosition } from './state.js';
import { t } from './texts.js';

const GAP = 22;
let ui = null;
let panel = null;
let hooks = null;
let side = 300;

/** A bar to slide a value along. `change` hears every move, `done` the last one. */
function slider(name, { max, step, spoken, change = () => {}, done }) {
  const fill = h('div', { class: 'fill' });
  const input = h('input', { type: 'range', min: 0, max, step, 'aria-label': t(name), tabindex: 0 });
  const el = h('div', { class: 'slider' }, h('div', { class: 'rail' }, fill), input);
  const self = { el, held: false, value: 0, max };
  const paint = () => {
    const share = self.max ? Math.min(self.value / self.max, 1) : 0;
    fill.style.transform = `translateX(${(share - 1) * 100}%)`;
  };
  self.set = (value, top = self.max) => {
    if (self.held) return;
    self.value = value;
    self.max = top;
    input.max = Math.max(top, 1);
    input.value = value;
    input.setAttribute('aria-valuetext', spoken(value, top));
    paint();
  };
  const at = (event) => {
    const box = el.getBoundingClientRect();
    self.value = Math.min(Math.max((event.clientX - box.left) / box.width, 0), 1) * self.max;
    paint();
    change(self.value);
  };
  el.addEventListener('pointerdown', (event) => {
    // The sheet under it must not follow.
    event.stopPropagation();
    if (!event.isPrimary || !self.max) return;
    el.setPointerCapture(event.pointerId);
    self.held = true;
    el.classList.add('held');
    at(event);
  });
  el.addEventListener('pointermove', (event) => { if (self.held) at(event); });
  const over = (event) => {
    if (!self.held) return;
    self.held = false;
    el.classList.remove('held');
    if (event.type === 'pointerup') done(self.value);
    else hooks.render();
  };
  el.addEventListener('pointerup', over);
  el.addEventListener('pointercancel', over);
  // With a keyboard or a screen reader.
  input.addEventListener('input', () => { self.value = Number(input.value); paint(); done(self.value); });
  return self;
}

/** One line that comes and goes when it is too long for its place. */
function marquee(className) {
  const inner = h('span');
  const el = h('div', { class: `marquee ${className}` }, inner);
  let moving = null;
  const set = (text) => {
    if (inner.textContent === text) return;
    inner.textContent = text;
    measure();
  };
  const measure = () => {
    moving?.cancel();
    moving = null;
    el.classList.remove('long');
    const over = inner.offsetWidth - el.clientWidth;
    if (over <= 1 || !el.clientWidth) return;
    el.classList.add('long');
    if (calm()) return;
    const away = `translateX(${-over - 26}px)`;
    moving = inner.animate([
      { transform: 'none', offset: 0 }, { transform: 'none', offset: 0.2 },
      { transform: away, offset: 0.5 }, { transform: away, offset: 0.7 }, { transform: 'none', offset: 1 },
    ], { duration: 7000 + over * 45, iterations: Infinity, easing: 'ease-in-out' });
  };
  return { el, set, measure };
}

export function build(player, mini, app, handlers) {
  hooks = handlers;
  panel = drawer(player, {
    progress(shown, time) {
      // The app steps back while the player comes over it.
      const move = time ? `transform ${time}ms ${EASE}` : 'none';
      app.style.transition = time ? `${move}, opacity ${time}ms` : 'none';
      app.style.transform = shown > 0 && !calm() ? `scale(${1 - Math.min(shown, 1) * 0.07})` : '';
      app.style.opacity = shown > 0 ? 1 - Math.min(shown, 1) * 0.6 : '';
    },
    opened() { hooks.opened(); measure(); },
    closed() { app.style.transform = app.style.opacity = app.style.transition = ''; hooks.closed(); },
  });
  const seek = slider('seek', {
    max: 1, step: 5000, spoken: (at, all) => t('timeOf', clock(at), clock(all)),
    change: (ms) => { ui.elapsed.textContent = clock(ms); ui.left.textContent = `-${clock(seek.max - ms)}`; },
    done: (ms) => actions.seek(ms),
  });
  let sent = 0;
  let later = 0;
  const volume = slider('volume', {
    max: 1000, step: 50, spoken: (value) => t('percent', Math.round(value / 10)),
    // Eight times a second at most: the finger is much faster.
    change(value) {
      clearTimeout(later);
      const wait = sent + 120 - performance.now();
      const go = () => { sent = performance.now(); actions.volume(Math.round(value)); };
      if (wait <= 0) go();
      else later = setTimeout(go, wait);
    },
    done(value) { clearTimeout(later); actions.volume(Math.round(value)); },
  });
  const tap = (run) => () => { knock(); run(); };
  ui = {
    player, mini, seek, volume,
    backdrop: h('div', { class: 'backdrop' }), miniBackdrop: h('div', { class: 'backdrop' }),
    where: h('div', { class: 'where' }), slides: h('div', { class: 'slides' }),
    title: marquee('title'), artists: marquee('artists'),
    heart: iconButton('heart', t('favourite'), tap(actions.favourite)),
    elapsed: h('span'), left: h('span'),
    shuffle: iconButton('shuffle', t('shuffle'), tap(actions.shuffle), 'toggle'),
    previous: iconButton('previous', t('previous'), tap(actions.previous), 'skip'),
    play: iconButton('play', t('play'), tap(actions.toggle), 'play'),
    next: iconButton('next', t('next'), tap(actions.next), 'skip'),
    repeat: iconButton('repeat', t('repeat'), tap(actions.repeat), 'toggle'),
    mute: iconButton('volume-low', t('mute'), tap(actions.mute)),
    upNext: h('button', { class: 'up-next', onclick: () => hooks.queue() }),
    miniArt: h('div', { class: 'mini-art' }), miniTitle: h('span', { class: 'title line' }), miniArtists: h('span', { class: 'artists line' }),
    miniPlay: iconButton('play', t('play'), tap(actions.toggle)), miniLine: h('i'),
  };
  for (const button of [ui.previous, ui.play, ui.next, ui.miniPlay]) $('.icon', button).classList.add('solid');
  ui.covers = h('div', { class: 'covers' }, ui.slides);
  ui.stage = h('div', { class: 'stage' },
    h('div', { class: 'topbar' },
      iconButton('down', t('closePlayer'), close), ui.where,
      iconButton('more', t('more'), () => hooks.menu(get('track')))),
    ui.covers,
    h('div', { class: 'info' }, h('div', { class: 'names' }, ui.title.el, ui.artists.el), ui.heart),
    h('div', { class: 'seek' }, seek.el, h('div', { class: 'times' }, ui.elapsed, ui.left)),
    h('div', { class: 'transport' }, ui.shuffle, ui.previous, ui.play, ui.next, ui.repeat),
    h('div', { class: 'loudness' }, ui.mute, volume.el, icon('volume-high')),
    ui.upNext);
  ui.idle = h('div', { class: 'stage', hidden: true },
    h('div', { class: 'topbar' }, iconButton('down', t('closePlayer'), close), h('div', { class: 'where' }), h('div', { class: 'icon-button' })),
    h('div', { class: 'idle' },
      h('div', { class: 'disc' }, icon('glyph')),
      h('h2', { text: t('nothing') }), h('p', { text: t('nothingText') }),
      h('button', { class: 'pill', onclick: tap(() => actions.start({ kind: 'flow' })) }, icon('play', 'solid'), h('span', { text: t('startFlow') })),
      h('button', { class: 'text-button', text: t('browse'), onclick: close })));
  player.setAttribute('aria-label', t('nowPlaying'));
  player.replaceChildren(ui.backdrop, h('div', { class: 'veil' }), ui.stage, ui.idle);

  const openButton = h('button', { class: 'open', 'aria-label': t('openPlayer'), onclick: () => open() },
    ui.miniArt, h('span', { class: 'names' }, ui.miniTitle, ui.miniArtists));
  const miniNext = iconButton('next', t('next'), tap(actions.next));
  $('.icon', miniNext).classList.add('solid');
  mini.replaceChildren(ui.miniBackdrop, h('div', { class: 'inside' }, openButton, ui.miniPlay, miniNext),
    h('div', { class: 'progress' }, ui.miniLine), h('div', { class: 'edge' }));
  slides.keys = [];
  touch(player, mini);
  new ResizeObserver(measure).observe(ui.covers);
}

export const isOpen = () => panel.isOpen;
export const open = (time) => panel.open(time);
export const close = () => panel.close();

let axis = null;
let touched = false;

/** The gestures, once for the life of the page: the elements they are on stay. */
function touch(player, mini) {
  if (touched) return;
  touched = true;
  follow(player, {
    begin(direction, { dy }, { target }) {
      axis = direction;
      if (direction === 'y') return dy > 0;
      return ui.covers.contains(target) && get('track') !== null;
    },
    move({ dx, dy }) {
      if (axis === 'y') return panel.pull(Math.max(dy, 0));
      const known = dx > 0 ? entry(get('index') - 1) : entry(get('index') + 1);
      drag = known ? dx : dx * 0.25;
      place(0);
    },
    end({ dx, dy, vx, vy }) {
      if (axis === 'y') return panel.release(Math.max(dy, 0), vy);
      const step = dx > 0 ? -1 : 1;
      const far = Math.abs(dx) > side * 0.35 || (Math.abs(vx) > 0.4 && Math.sign(vx) === Math.sign(dx));
      const index = get('index');
      speed = vx;
      // The state changes, and the covers go on from where the finger left them.
      if (far && index !== null && entry(index + step)) { knock(); actions.jump(index + step); }
      if (drag) { drag = 0; place(settle(dx, vx)); }
      speed = 0;
    },
  });
  follow(mini, {
    begin: (direction, { dy }) => direction === 'y' && dy < 0,
    move: ({ dy }) => panel.pull(Math.min(dy, 0)),
    end: ({ dy, vy }) => panel.release(Math.min(dy, 0), vy),
  });
}

/** How far the finger pulled the covers, and how fast it left them. */
let drag = 0;
let speed = 0;

function place(time) {
  ui.slides.style.transition = time && !calm() ? `transform ${time}ms ${EASE}` : 'none';
  ui.slides.style.transform = `translate3d(${drag}px, 0, 0)`;
}

/** The covers before, at and after the one playing. The ones already there move, never reload. */
function slides() {
  const index = get('index');
  const track = get('track');
  const around = index === null ? [null, track, null] : [entry(index - 1), track, entry(index + 1)];
  const key = (item, i) => item && `${index === null ? '' : index + i - 1}:${item.id}`;
  const keys = around.map(key);
  if (keys.join() === slides.keys.join()) return;
  const before = slides.keys;
  slides.keys = keys;
  const old = new Map([...ui.slides.children].map((el) => [el.dataset.key, el]));
  // By track too: the queue may have been numbered again around the same one.
  const find = (item, i) => old.get(keys[i]) ?? [...old.values()].find((el) => el.dataset.key.endsWith(`:${item.id}`));
  const shown = around.map((item, i) => {
    if (!item) return null;
    const el = find(item, i) ?? h('div', { class: 'slide' }, big(item));
    old.delete(el.dataset.key);
    el.dataset.key = keys[i];
    el.style.transform = `translateX(${(i - 1) * (side + GAP)}px)`;
    // Over the shadows of the others.
    el.style.zIndex = i === 1 ? 1 : 0;
    return el;
  });
  const from = before.indexOf(keys[1]);
  const same = before[1]?.endsWith(`:${track?.id}`);
  ui.slides.replaceChildren(...shown.filter(Boolean));
  if (from >= 0 && from !== 1) {
    // From the side it was on, and from where the finger was.
    const start = drag + (from - 1) * (side + GAP);
    drag = start;
    place(0);
    ui.slides.getBoundingClientRect();
    drag = 0;
    place(speed ? settle(start, speed) : 420);
  } else if (before.length && !same && shown[1]) {
    glide(shown[1].firstChild, 'scale(.86)', { opacity: 0, time: 500, to: ui.covers.classList.contains('paused') ? 'scale(.9)' : 'none' });
  }
}

/** The large cover, over the small one that the lists have shown already. */
function big(track) {
  const el = art(track.cover, 160, { eager: true });
  const large = art(track.cover, 800, { eager: true }).querySelector('img');
  if (large) el.append(large);
  return el;
}

function measure() {
  if (!ui?.covers.clientHeight) return;
  const { clientWidth: width, clientHeight: height } = ui.covers;
  const gutter = parseFloat(getComputedStyle(ui.stage).getPropertyValue('--gutter')) || 26;
  const room = height - 36;
  const next = Math.floor(Math.max(90, Math.min(width - 2 * gutter, room, 520)));
  ui.covers.style.setProperty('--cover', `${next}px`);
  if (next !== side) {
    side = next;
    [...ui.slides.children].forEach((el) => {
      el.style.transform = `translateX(${(slides.keys.indexOf(el.dataset.key) - 1) * (side + GAP)}px)`;
    });
  }
  ui.title.measure();
  ui.artists.measure();
}

/** What `render` showed last, to touch only what changed. */
let last = {};
const news = (name, value) => { const is = last[name] !== value; last[name] = value; return is; };

export function reset() { last = {}; }

export function render(accent) {
  const track = get('track');
  const playing = get('playing');
  ui.stage.hidden = !track;
  ui.idle.hidden = Boolean(track);
  ui.mini.classList.toggle('away', !track);
  if (news('computer', computer)) ui.where.replaceChildren(t('nowPlaying'), h('b', { class: 'line', text: computer }));
  if (news('backdrop', `${track?.cover} ${track ? '' : accent}`)) show(track?.cover ?? null, accent, ui.backdrop, ui.miniBackdrop);
  ui.covers.classList.toggle('paused', !playing);
  slides();
  if (track && news('track', `${track.id} ${track.title} ${track.artists}`)) {
    ui.title.set(track.title);
    ui.artists.set(track.artists);
    ui.miniArt.replaceChildren(art(track.cover, 160, { eager: true }));
    ui.miniTitle.textContent = track.title;
    ui.miniArtists.textContent = track.artists;
    for (const el of [ui.title.el, ui.artists.el]) glide(el, 'translateY(6px)', { opacity: 0 });
  }
  if (news('playing', playing)) {
    for (const button of [ui.play, ui.miniPlay]) {
      setIcon(button, playing ? 'pause' : 'play');
      button.setAttribute('aria-label', t(playing ? 'pause' : 'play'));
    }
  }
  const favourite = get('favourite');
  if (news('favourite', favourite)) {
    ui.heart.classList.toggle('liked', favourite);
    ui.heart.setAttribute('aria-label', t(favourite ? 'unfavourite' : 'favourite'));
    if (favourite && !calm()) $('.icon', ui.heart).animate([{ transform: 'scale(.6)' }, { transform: 'scale(1.25)' }, { transform: 'none' }], { duration: 420, easing: EASE });
  }
  const shuffle = get('shuffle');
  ui.shuffle.dataset.on = shuffle;
  ui.shuffle.setAttribute('aria-pressed', shuffle);
  const repeat = get('repeat');
  if (news('repeat', repeat)) {
    ui.repeat.dataset.on = repeat !== 'off';
    setIcon(ui.repeat, repeat === 'one' ? 'repeat-one' : 'repeat');
    ui.repeat.setAttribute('aria-label', `${t('repeat')} : ${t({ off: 'repeatOff', all: 'repeatAll', one: 'repeatOne' }[repeat])}`);
  }
  const silent = get('muted') || get('volume') === 0;
  if (news('silent', silent)) setIcon(ui.mute, silent ? 'volume-off' : 'volume-low');
  ui.mute.setAttribute('aria-label', t(get('muted') ? 'unmute' : 'mute'));
  ui.volume.set(get('muted') ? 0 : get('volume'), 1000);
  renderNext();
  tick();
}

function renderNext() {
  const index = get('index');
  const following = index === null ? null : entry(index + 1) ?? (get('repeat') === 'all' ? entry(0) : null);
  if (!news('next', following ? `${following.id} ${following.title}` : '')) return;
  ui.upNext.replaceChildren(
    following ? art(following.cover, 160) : h('span', { class: 'art' }, icon('queue')),
    h('span', { class: 'names' },
      h('small', { text: t('upNext') }),
      h('span', { class: 'line', text: following ? `${following.title} · ${following.artists}` : t('lastOne') })),
    icon('queue'));
}

/** The time goes by. */
export function tick() {
  const duration = get('duration');
  const position = getPosition();
  ui.seek.set(position, duration);
  if (!ui.seek.held) {
    const [elapsed, left] = [clock(position), duration ? `-${clock(duration - position)}` : ''];
    if (ui.elapsed.textContent !== elapsed) ui.elapsed.textContent = elapsed;
    if (ui.left.textContent !== left) ui.left.textContent = left;
  }
  ui.miniLine.style.transform = `translateX(${(duration ? position / duration - 1 : -1) * 100}%)`;
}
