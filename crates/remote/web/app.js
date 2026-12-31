// Puts the page together: what is shown, and what comes over it.
import * as browse from './browse.js';
import { $, art, drawer, follow, h, icon, knock, toast } from './dom.js';
import * as link from './link.js';
import * as player from './player.js';
import { actions, get, isKnown, receive, watch } from './state.js';
import { setLanguage, t } from './texts.js';

const app = $('#app');
const sheet = $('#sheet');
const scrim = $('#scrim');
const gate = $('#gate');
const banner = $('#banner');

// An iPhone takes the start_url of a manifest for its icon, where the code for the new icon could
// not go: it only gets the meta tags.
if (!link.isApple) document.head.append(h('link', { rel: 'manifest', href: '/manifest.json' }));

// Colours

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

let accent = '';

function paint() {
  const wanted = get('accent') ?? '#FF4F1F';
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

// What is on top gets the attention, and the back button of the phone closes it.

let ignored = 0;
let guarded = false;

const closable = () => !sheetPanel.isOpen && !player.isOpen() && browse.depth() === 0 ? false : true;

function closeTop() {
  if (sheetPanel.isOpen) sheetPanel.close();
  else if (player.isOpen()) player.close();
  else browse.pop();
}

/** One entry in the history stands for whatever can be closed. */
function moved() {
  app.inert = player.isOpen() || sheetPanel.isOpen;
  $('#player').inert = sheetPanel.isOpen;
  if (closable() && !guarded) {
    guarded = true;
    history.pushState({ over: true }, '');
  } else if (!closable() && guarded) {
    guarded = false;
    ignored += 1;
    history.back();
  }
}

addEventListener('popstate', () => {
  if (ignored) { ignored -= 1; return; }
  guarded = false;
  if (closable()) closeTop();
  moved();
});

// The sheet of actions

const sheetPanel = drawer(sheet, {
  progress(shown, time) {
    scrim.style.transition = time ? `opacity ${time}ms` : 'none';
    scrim.style.opacity = Math.min(shown, 1) * 0.6;
  },
  opened: moved,
  closed() {
    scrim.hidden = true;
    onSheetClosed?.();
    onSheetClosed = null;
    // A screen reader goes on from where it was.
    const lost = document.activeElement === document.body || sheet.contains(document.activeElement);
    if (opener?.isConnected && lost) opener.focus({ preventScroll: true });
    opener = null;
  },
});
let onSheetClosed = null;
/** What had the focus before the sheet. */
let opener = null;
scrim.addEventListener('click', () => closeSheet());
addEventListener('keydown', (event) => { if (event.key === 'Escape' && closable()) { closeTop(); moved(); } });
follow(sheet, {
  begin: (axis, { dy }) => axis === 'y' && dy > 0,
  move: ({ dy }) => sheetPanel.pull(Math.max(dy, 0)),
  end: ({ dy, vy }) => { sheetPanel.release(Math.max(dy, 0), vy); moved(); },
});

function openSheet(label, ...content) {
  if (!sheetPanel.isOpen) opener = document.activeElement;
  sheet.setAttribute('aria-label', label);
  sheet.replaceChildren(h('div', { class: 'grip' }), ...content.filter(Boolean));
  scrim.hidden = false;
  sheetPanel.open(400);
  sheet.querySelector('button')?.focus({ preventScroll: true });
}

function closeSheet() {
  sheetPanel.close(280);
  moved();
}

function action(name, text, run, { small, danger } = {}) {
  return h('button', { class: `action${danger ? ' danger' : ''}`, onclick: run }, icon(name), h('span', {}, text, small && h('small', { text: small })));
}

function menu(track, source) {
  if (!track) return;
  const act = (run, said, glyph) => () => { knock(); const sent = run(); closeSheet(); if (sent && said) toast(t(said), glyph); };
  const playing = track.id === get('track')?.id && !source && player.isOpen();
  openSheet(t('actionsFor', track.title),
    about(art(track.cover, 160, { eager: true }), track.title, h('span', { class: 'line', text: [track.artists, track.album].filter(Boolean).join(' · ') })),
    !playing && action('play', t('playNow'), act(() => (source ? actions.startAt(source, track.id) : actions.start({ kind: 'track', id: track.id })))),
    action('play-next', t('playNext'), act(() => actions.playNext(track.id), 'willPlayNext', 'play-next')),
    action('enqueue', t('enqueue'), act(() => actions.enqueue(track.id), 'enqueued')),
    playing && action('queue', t('tabQueue'), () => { closeSheet(); showQueue(); }),
    playing && action('phone', t('remoteOf', link.computer), () => device()));
}

/** What starts a sheet about something to listen to. */
const about = (picture, title, text) => h('header', {}, picture, h('div', { class: 'names' }, h('b', { class: 'line', text: title }), text));

/** The actions on a row of the queue: `row.index` and `row.track` tell its entry as it moves. */
function queueMenu(row) {
  const { track } = row;
  const place = h('span', { class: 'line', role: 'status' });
  const at = () => row.index - (get('index') ?? -1);
  // Its entry may leave the queue, or start to play, while the sheet is open.
  const act = (run, said, glyph) => async () => {
    knock();
    closeSheet();
    if (await run() && said) toast(t(said), glyph);
  };
  const move = (to) => () => { knock(); actions.place(row.index, track.id, to()); refresh(); };
  const { start, total, tracks } = get('queue');
  const above = (index) => { const next = get('queue').tracks[index - get('queue').start]; return { after: { index, track: next?.id } }; };
  const up = action('up', t('moveUp'), move(() => (at() <= 2 ? 'next' : above(row.index - 2))));
  const down = action('down-one', t('moveDown'), move(() => above(row.index + 1)));
  const known = start + tracks.length;
  const refresh = () => {
    place.textContent = [track.artists, at() > 0 && t('place', at())].filter(Boolean).join(' · ');
    up.disabled = at() <= 1;
    down.disabled = row.index >= Math.min(known, get('queue').total) - 1;
    if (document.activeElement === document.body && !up.disabled !== !down.disabled) (up.disabled ? down : up).focus();
  };
  refresh();
  const distance = at();
  openSheet(t('actionsFor', track.title),
    about(art(track.cover, 160, { eager: true }), track.title, place),
    h('div', { class: 'actions' },
      distance !== 0 && action('play', t('playNow'), act(() => actions.jump(row.index, track.id))),
      distance !== 0 && distance !== 1 && action('play-next', t('playNext'), act(() => actions.place(row.index, track.id, 'next'), 'willPlayNext', 'play-next')),
      distance > 0 && h('div', { class: 'pair' }, up, down),
      distance !== 0 && row.index < total - 1 && action('enqueue', t('moveLast'), act(() => actions.place(row.index, track.id, 'last'), 'movedLast')),
      action('close', t('removeFromQueue'), act(() => actions.remove(row.index, track.id), 'removed'), { danger: true })));
}

function askClear() {
  const index = get('index');
  const count = get('queue').total - (index === null ? 0 : index + 1);
  openSheet(t('clearAsk'), h('h2', { text: t('clearAsk') }), h('p', { class: 'about', text: t('clearText', count) }),
    h('div', { class: 'buttons' },
      h('button', { class: 'pill quiet', text: t('cancel'), onclick: closeSheet }),
      h('button', { class: 'pill danger', text: t('clearQueue'), async onclick() { knock(); closeSheet(); if (await actions.clear()) toast(t('cleared')); } })));
}

/** What can be done with a whole album, playlist… */
function listMenu(title, picture, source, text) {
  const add = (next, said, glyph) => async () => {
    knock();
    closeSheet();
    const done = await actions.addAll(source, next);
    if (link.status === 'on') toast(t(done ? said : 'notAdded'), done ? glyph : 'alert');
  };
  openSheet(t('actionsFor', title), about(picture, title, h('span', { class: 'line', text })),
    action('play-next', t('playNext'), add(true, 'willPlayNext', 'play-next')),
    action('enqueue', t('enqueue'), add(false, 'enqueued', 'check')));
}

function device() {
  openSheet(t('remoteOf', link.computer),
    h('header', {}, h('span', { class: 'tile' }, icon('computer')), h('div', { class: 'names' }, h('b', { class: 'line', text: link.computer }), h('span', {}, h('i', { class: 'dot' }), `${t('connectedTo')} DeezRust`))),
    !link.atHome && action('add', t('install'), install, { small: t('installText') }),
    action('unpaired', t('forget'), askForget, { small: t('forgetText'), danger: true }));
}

function askForget() {
  openSheet(t('forgetAsk'), h('h2', { text: t('forgetAsk') }), h('p', { class: 'about', text: t('forgetText') }),
    h('div', { class: 'buttons' },
      h('button', { class: 'pill quiet', text: t('cancel'), onclick: closeSheet }),
      h('button', { class: 'pill danger', text: t('forget'), onclick() { closeSheet(); link.forget(); } })));
}

function install() {
  // The ten minutes start here.
  link.offerAgain();
  openSheet(t('install'), h('h2', { text: t('install') }), h('p', { class: 'about', text: t('installText') }),
    h('ol', { class: 'steps' }, t(link.isApple ? 'installIos' : 'installOther').map((text) => h('li', { text }))),
    link.isApple && h('p', { class: 'about', text: t('installIosNote') }),
    h('div', { class: 'buttons' }, h('button', { class: 'pill quiet', text: t('close'), onclick: closeSheet })));
}

/** The number to compare, in two halves: easier to keep in mind from one screen to the other. */
const bigNumber = (digits) => h('div', { class: 'number', 'aria-label': digits }, h('span', { text: digits.slice(0, 2) }), h('span', { text: digits.slice(2) }));

let joining = false;
/** The question came before there was an app to ask it in. */
let early = null;

/** The icon of this phone's home screen asks to join; null when it no longer does. */
function askJoin(id, digits) {
  early = id && !built ? [id, digits] : null;
  if (early) return;
  if (!id) { if (joining) closeSheet(); return; }
  const answer = (yes) => () => {
    knock();
    const sent = link.answerJoin(id, yes);
    closeSheet();
    if (sent && yes) toast(t('joined'));
  };
  openSheet(t('joinAsk'), h('h2', { text: t('joinAsk') }), h('p', { class: 'about', text: t('joinText') }), bigNumber(digits),
    h('div', { class: 'buttons' },
      h('button', { class: 'pill quiet', text: t('joinNo'), onclick: answer(false) }),
      h('button', { class: 'pill', text: t('joinYes'), onclick: answer(true) })));
  joining = true;
  onSheetClosed = () => { joining = false; };
}

// The finger

let touched = -Infinity;
for (const name of ['pointerdown', 'pointermove', 'keydown']) {
  addEventListener(name, () => { touched = performance.now(); }, { capture: true, passive: true });
}

/** Waits for a moment when nothing would be cut short; false when none comes in `patience` ms. */
async function quiet(patience = 8000) {
  const end = performance.now() + patience;
  while (performance.now() < end) {
    const busy = performance.now() - touched < 1500 || sheetPanel.isOpen || document.visibilityState !== 'visible';
    if (!busy && link.status === 'on') return true;
    await new Promise((resolve) => setTimeout(resolve, 200));
  }
  return false;
}

/** Goes to `url` without a trace of this page: the back button must not bring it back. */
async function leave(url) {
  if (guarded) {
    guarded = false;
    ignored += 1;
    const gone = new Promise((resolve) => { addEventListener('popstate', resolve, { once: true }); setTimeout(resolve, 500); });
    history.back();
    await gone;
  }
  location.replace(url);
}

const SUGGESTED = 'deezrust.home';
let suggestion = 0;

/**
 * An iPhone forgets what a site keeps after a week without a visit, our secret included; not
 * for the icons of its home screen. Said once, when the person is not doing anything.
 */
function suggestHome() {
  clearTimeout(suggestion);
  if (!link.isApple || link.atHome) return;
  suggestion = setTimeout(async () => {
    try {
      if (localStorage.getItem(SUGGESTED) || !await quiet(120_000)) return;
      localStorage.setItem(SUGGESTED, 'yes');
    } catch {
      return;
    }
    openSheet(t('keepTitle'), h('h2', { text: t('keepTitle') }), h('p', { class: 'about', text: t('keepText') }),
      h('div', { class: 'buttons' },
        h('button', { class: 'pill quiet', text: t('later'), onclick: closeSheet }),
        h('button', { class: 'pill', text: t('showHow'), onclick: install })));
  }, 20_000);
}

// Before the app: pairing, waiting, and what went wrong

let gateShown = 'splash';
/** Loaded once, while DeezRust is there: it is mostly shown when it no longer is. */
const logo = h('img', { src: '/icon.svg', alt: '' });
/** The number on the gate, if it shows one. */
let numberShown = '';

function scene(glyph, trying) {
  return h('div', { class: `scene${trying ? ' trying' : ''}`, 'aria-hidden': 'true' },
    h('div', { class: 'device' }, icon('phone')), h('div', { class: 'wire' }, h('i'), h('i'), h('i')),
    h('div', { class: 'device own' }, icon(glyph)));
}

function codeForm() {
  const input = h('input', { type: 'text', autocomplete: 'off', autocapitalize: 'off', autocorrect: 'off', spellcheck: 'false', inputmode: 'url', enterkeyhint: 'go' });
  const wrong = h('div', { class: 'wrong', role: 'alert' });
  const submit = (event) => {
    event.preventDefault();
    const code = link.readCode(input.value);
    if (code) link.pairWith(code);
    else wrong.textContent = t('codeWrong');
  };
  return h('form', { onsubmit: submit }, h('label', {}, t('codeLabel'), input), wrong, h('button', { type: 'submit', class: 'pill', text: t('connect') }));
}

const GATES = {
  pairing: () => [scene('glyph', true), h('h1', { text: t('pairing') }), h('p', { text: t('pairingText') })],
  unpaired: () => [scene('scan'), h('h1', { text: t('unpaired') }), h('p', { text: t('unpairedText') })],
  joining: () => [scene('unpaired', true), h('h1', { text: t('homeUnpaired') }), h('p', { text: t('homeUnpairedText') }), bigNumber(link.number),
    h('ol', { class: 'steps' }, t('homeSteps').map((text) => h('li', { text }))),
    h('p', { class: 'small', text: t('homeUnpairedNote') })],
  declined: () => [scene('unpaired'), h('h1', { text: t('declined') }), h('p', { text: t('declinedText') })],
  code: () => [scene('expired'), h('h1', { text: t('badCode') }), h('p', { text: t('badCodeText') })],
  removed: () => [scene('unpaired'), h('h1', { text: t('removedTitle') }), h('p', { text: t('removedText') })],
  busy: () => [scene('wait'), h('h1', { text: t('busy') }), h('p', { text: t('busyText') })],
  unreachable: () => [scene('unreachable', true), h('h1', { text: t('unreachable') }), h('p', { text: t('unreachableText') }),
    h('ul', { class: 'checks' }, ['computer', 'open', 'wifi'].map((name, i) => h('li', {}, icon(name), h('span', { text: t('checks')[i] })))),
    h('p', { class: 'small', text: t(link.byName ? 'nameUnreachableNote' : link.atHome ? 'homeUnreachableNote' : 'unreachableNote') })],
  signedOut: () => [scene('account'), h('h1', { text: t('signedOut') }), h('p', { text: t('signedOutText') })],
};

/** Shows the screen `name` over everything; null for the app itself. */
function showGate(name) {
  if (name === gateShown && (name !== 'joining' || link.number === numberShown)) return;
  const before = gateShown;
  numberShown = link.number;
  gateShown = name;
  app.hidden = name !== null && !isKnown();
  if (!name) {
    gate.classList.add('out');
    gate.inert = true;
    setTimeout(() => { if (!gateShown) { gate.hidden = true; gate.replaceChildren(); } }, 420);
    return;
  }
  gate.hidden = false;
  gate.inert = false;
  void gate.offsetWidth;
  gate.classList.remove('out');
  if (name === 'splash') return;
  const foot = h('div', { class: 'foot' });
  if (name === 'unreachable') foot.append(h('button', { class: 'pill', text: t('retry'), onclick() { knock(); link.retryNow(); } }));
  const isIcon = link.isApple && link.atHome;
  if (name === 'declined' || (name === 'removed' && isIcon)) foot.append(h('button', { class: 'pill', text: t(name === 'declined' ? 'askAgain' : 'linkIcon'), onclick() { knock(); link.askToJoin(); } }));
  if (['unpaired', 'code', 'removed', 'joining', 'declined'].includes(name)) {
    const button = h('button', { class: 'text-button', text: t('haveCode'), onclick() { foot.replaceChildren(codeForm()); foot.querySelector('input').focus(); } });
    foot.append(button);
  }
  const middle = h('div', { class: 'middle' }, GATES[name]());
  gate.replaceChildren(h('div', { class: 'brand' }, logo, h('span', { class: 'wordmark', text: 'DeezRust' })), middle, foot);
  if (before !== null) middle.animate?.([{ opacity: 0, transform: 'translateY(14px)' }, { opacity: 1, transform: 'none' }], { duration: 420, easing: 'ease-out' });
}

// How long the connection has been gone

let lostSince = null;
let lostTimer = 0;

function follows() {
  const { status } = link;
  const lost = ['lost', 'connecting', 'pairing'].includes(status);
  if (!lost) { lostSince = null; clearTimeout(lostTimer); } else if (lostSince === null) {
    lostSince = performance.now();
    lostTimer = setTimeout(refreshStatus, 1000);
  }
  const gone = lostSince === null ? 0 : performance.now() - lostSince;
  document.body.classList.toggle('lost', status === 'lost' && gone > 900);
  let news = null;
  let name = null;
  if (['unpaired', 'code', 'removed', 'busy', 'joining', 'declined'].includes(status)) name = status;
  else if (lost && gone > 7000) name = 'unreachable';
  else if (status === 'pairing') name = 'pairing';
  else if (!isKnown()) name = 'splash';
  else if (status === 'lost') news = gone > 900 ? 'reconnecting' : null;
  else if (!get('signedIn')) name = 'signedOut';
  else if (!get('online')) news = 'offline';
  showGate(name);
  document.body.classList.toggle('offline', news === 'offline');
  if (news !== banner.dataset.news) {
    banner.dataset.news = news;
    banner.hidden = !news;
    banner.replaceChildren(...(news ? [news === 'offline' ? icon('offline') : h('i', { class: 'spinner' }), h('span', { class: 'line', text: t(news) })] : []));
  }
}

function refreshStatus() {
  follows();
  if (lostSince !== null) lostTimer = setTimeout(refreshStatus, 1000);
}

// The app itself

let built = false;

function showQueue() {
  browse.select('queue');
  player.close();
  moved();
}

function build() {
  built = true;
  player.build($('#player'), $('#mini'), app, { menu, queue: showQueue, opened: moved, closed: moved, render });
  browse.build($('#screens'), $('#tabs'), { menu, queueMenu, askClear, listMenu, device, moved, play: () => player.open() });
}

function render() {
  if (!isKnown()) return;
  const language = get('language');
  if (language && setLanguage(language)) {
    player.reset();
    const open = built && player.isOpen();
    built = false;
    // The gate is written again as well.
    if (gateShown && gateShown !== 'splash') gateShown = '';
    build();
    if (open) player.open(0);
  }
  paint();
  if (!built) {
    build();
    app.hidden = false;
    // The remote is for what plays now: that comes first.
    if (get('track')) player.open(0);
  }
  player.render(accent);
  browse.render(player.isOpen());
  follows();
  if (early) askJoin(...early);
}

watch(render);
let wasLost = false;
document.body.dataset.started = 'yes';
link.start({
  status(status) {
    if (status === 'on' && wasLost && built) { player.reset(); player.render(accent); browse.refresh(); }
    wasLost = status !== 'on';
    follows();
  },
  state: (message) => document.fonts.ready.then(() => receive(message)),
  quiet,
  leave,
  settled: suggestHome,
  join: askJoin,
});
follows();

setInterval(() => { if (built && document.visibilityState === 'visible') player.tick(); }, 250);

// Two fingers, or two taps, do not zoom an app.
document.addEventListener('gesturestart', (event) => event.preventDefault());
document.addEventListener('contextmenu', (event) => { if (!event.target.closest('input')) event.preventDefault(); });
