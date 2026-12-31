// The page of a guest: what plays, what comes next, and a search to add to it. Nothing else can
// be asked from here, nor would DeezRust answer (see `GuestMessage` in src/wire.rs).
import { show } from './backdrop.js';
import { paint } from './colours.js';
import { $, art, calm, clock, failed, glide, h, icon, iconButton, knock, notice, toast } from './dom.js';
import * as link from './guest-link.js';
import { setLanguage, t } from './texts.js';

const party = $('#party');
const search = $('#search');
const gate = $('#gate');
const banner = $('#banner');

/** What DeezRust told. */
const state = { track: null, by: null, playing: false, duration: 0, next: [], more: 0, mine: [], limit: 0, name: '', ready: true, accent: null, language: null };
let position = { ms: 0, at: performance.now() };
let known = false;
/** The tracks on their way in, or out. */
const busy = new Set();

function getPosition() {
  const ms = position.ms + (state.playing ? performance.now() - position.at : 0);
  return Math.max(0, state.duration ? Math.min(ms, state.duration) : ms);
}

// Rows

const beat = () => h('span', { class: 'beat' }, h('i'), h('i'), h('i'));

/** Who added a track, the owner of the computer aside. */
function sign(by) {
  if (!by) return null;
  return h('span', { class: `guest${by.me ? ' me' : ''}` }, icon('guest'), h('span', { class: 'line', text: by.me ? t('yours') : by.name }));
}

function row(track, { by, under, button } = {}) {
  return h('div', { class: 'row', 'data-track': track.id },
    h('div', { class: 'main' }, art(track.cover, 160),
      h('span', { class: 'names' }, h('span', { class: 'title line', text: track.title }),
        h('span', { class: 'by' }, track.explicit && h('span', { class: 'badge', text: 'E', 'aria-label': t('explicit') }),
          h('span', { class: 'line', text: under ?? track.artists }), sign(by)))),
    button);
}

/** Writes `rows` in `list`: the ones that stay move to their place, the new ones come in. */
function lay(list, rows) {
  const seen = new Map();
  const name = (el) => { const id = el.dataset.track; const n = (seen.get(id) ?? 0) + 1; seen.set(id, n); return `${id} ${n}`; };
  const before = new Map([...list.children].map((el) => [name(el), el.getBoundingClientRect().top]));
  seen.clear();
  list.replaceChildren(...rows);
  if (!before.size || calm()) return;
  for (const el of rows) {
    const top = el.getBoundingClientRect().top;
    if (top > innerHeight + 200) break;
    const from = before.get(name(el));
    if (from === undefined) glide(el, 'translateY(14px)', { opacity: 0 });
    else if (Math.abs(from - top) > 1) glide(el, `translateY(${from - top}px)`);
  }
}

// The party: what plays, my tracks, what comes

let view = null;

function build() {
  const glow = h('div', { class: 'backdrop' });
  const cover = h('div', { class: 'cover' });
  const title = h('h1');
  const artists = h('p', { class: 'line' });
  const by = h('div', { class: 'signed' });
  const fill = h('div', { class: 'fill' });
  const times = [h('span'), h('span')];
  const now = h('section', { class: 'now-card', 'aria-label': t('nowPlaying') }, cover,
    h('div', { class: 'about' }, by, title, artists,
      h('div', { class: 'progress', 'aria-hidden': 'true' }, h('div', { class: 'rail' }, fill), h('div', { class: 'times' }, times))));
  const idle = notice('music', t('guestNothing'), t('guestNothingText'));
  const mine = h('div', { class: 'rows' });
  const count = h('span', { class: 'count' });
  const mineSection = h('section', { class: 'mine' }, h('div', { class: 'section-head wide' }, h('h2', { text: t('yourTracks') }), count), mine);
  const next = h('div', { class: 'rows' });
  const more = h('p', { class: 'note' });
  const empty = h('p', { class: 'note', text: t('guestQueueEmptyText') });
  const nextSection = h('section', {}, h('div', { class: 'section-head wide' }, h('h2', { text: t('upNext') })), next, more, empty);
  const name = h('span', { class: 'line' });
  party.replaceChildren(
    h('div', { class: 'glow' }, glow),
    h('div', { class: 'stage-side' },
      h('header', { class: 'head wide' }, h('div', { class: 'brand wordmark' }, h('img', { src: '/icon.svg', alt: '' }), h('span', { text: 'DeezRust' })),
        h('div', { class: 'chip' }, h('span', { class: 'inside' }, icon('party'), name))),
      now, idle),
    h('div', { class: 'lists' }, mineSection, nextSection),
    h('div', { class: 'call' }, h('button', { class: 'pill', onclick: openSearch }, icon('plus'), h('span', { text: t('addTrack') }))));
  view = { glow, cover, title, artists, by, fill, times, now, idle, mine, mineSection, count, next, nextSection, more, empty, name };
  buildSearch();
}

let shownTrack;
let shownNext = '';

function render() {
  if (!known) return;
  if (state.language && setLanguage(state.language)) view = null;
  if (!view) {
    shownTrack = undefined;
    shownNext = '';
    build();
    gateShown = gateShown === 'splash' ? 'splash' : '';
  }
  paint(state.accent);
  document.body.classList.toggle('is-playing', state.playing);
  const { track } = state;
  view.name.textContent = state.name;
  view.now.hidden = !track;
  view.idle.hidden = Boolean(track);
  const key = JSON.stringify(track);
  if (key !== shownTrack) {
    renderButtons();
    const first = shownTrack === undefined;
    shownTrack = key;
    show(track?.cover ?? null, state.accent, view.glow);
    if (track) {
      const picture = art(track.cover, 500, { eager: true });
      picture.append(beat());
      view.cover.replaceChildren(picture);
      view.title.textContent = track.title;
      view.artists.textContent = track.artists;
      if (!first) glide(view.now, 'translateY(10px)', { opacity: 0, time: 450 });
    }
  }
  view.by.replaceChildren(...[state.by && h('span', { class: `guest${state.by.me ? ' me' : ''}` }, icon(state.by.me ? 'party' : 'guest'), h('span', { class: 'line', text: state.by.me ? t('yours') : t('addedBy', state.by.name) }))].filter(Boolean));
  const next = JSON.stringify([state.next, state.mine, state.more, [...busy]]);
  if (next !== shownNext) {
    shownNext = next;
    const back = ({ track: { id, title } }) => {
      const button = iconButton('close', t('takeBack', title), () => takeBack(id));
      button.disabled = busy.has(id);
      return button;
    };
    view.mineSection.hidden = !state.mine.length;
    view.count.textContent = t('ofLimit', state.mine.length, state.limit);
    lay(view.mine, state.mine.map((entry) => row(entry.track, { under: `${t('inTracks', entry.place)} · ${entry.track.artists}`, button: back(entry) })));
    lay(view.next, state.next.map((entry) => row(entry.track, { by: entry.by })));
    view.nextSection.hidden = !track && !state.next.length;
    view.more.hidden = !state.more;
    view.more.textContent = t('andMore', state.more);
    view.empty.hidden = state.next.length > 0;
    renderButtons();
  }
  tick();
}

function tick() {
  if (!view || !state.track) return;
  const ms = getPosition();
  view.fill.style.transform = `translateX(${state.duration ? (ms / state.duration) * 100 - 100 : -100}%)`;
  view.times[0].textContent = clock(ms);
  view.times[1].textContent = clock(state.duration);
}

async function takeBack(id) {
  knock();
  busy.add(id);
  render();
  const { done, slow, lost } = await link.takeBack(id);
  busy.delete(id);
  render();
  if (done) toast(t('takenBack'));
  else if (!lost) toast(t(slow ? 'slow' : 'tooLate'), slow ? 'wait' : 'alert');
}

// The search

let input = null;
let results = null;
let found = [];
let asked = '';
let timer = 0;

const bones = (count) => Array.from({ length: count }, (_, i) => {
  const line = (width) => { const el = h('div', { class: 'bone text' }); el.style.width = `${width}%`; return el; };
  return h('div', { class: 'row', 'aria-hidden': 'true' }, h('div', { class: 'main' }, h('div', { class: 'bone square' }), h('div', { class: 'names' }, line(38 + (i * 17) % 34), line(22 + (i * 11) % 20))));
});

function buildSearch() {
  const typed = input?.value ?? '';
  input = h('input', { type: 'search', placeholder: t('guestSearchHint'), 'aria-label': t('tabSearch'), autocomplete: 'off', autocapitalize: 'off', autocorrect: 'off', spellcheck: 'false', enterkeyhint: 'search', maxlength: 200 });
  input.value = typed;
  const clear = iconButton('close', t('clear'), () => { input.value = ''; changed(); input.focus(); });
  clear.hidden = !typed;
  input.addEventListener('input', () => { clear.hidden = !input.value; changed(); });
  results = h('div', { class: 'results' });
  results.addEventListener('touchmove', () => input.blur(), { passive: true });
  search.replaceChildren(
    h('form', { class: 'search-bar wide', role: 'search', onsubmit: (event) => { event.preventDefault(); input.blur(); changed(0); } },
      iconButton('back', t('back'), closeSearch), h('div', { class: 'field' }, icon('search'), input, clear)),
    h('div', { class: 'search-scroll' }, results));
  asked = '';
  changed(0);
}

/** Each search is a request to Deezer: only once the finger rests. */
function changed(wait = 450) {
  clearTimeout(timer);
  if (!input.value.trim()) {
    asked = '';
    found = [];
    results.classList.remove('old');
    return results.replaceChildren(notice('search', t('searchTitle'), t('guestSearchText')));
  }
  timer = setTimeout(run, wait);
}

async function run() {
  const text = input.value.trim();
  if (!text || text === asked) return;
  asked = text;
  if (!found.length) results.replaceChildren(h('div', { class: 'rows' }, bones(8)));
  else results.classList.add('old');
  const answer = await link.search(text);
  if (asked !== text) return;
  if (answer.slow) {
    asked = '';
    timer = setTimeout(run, 2200);
    return;
  }
  results.classList.remove('old');
  if (!answer.tracks) {
    asked = '';
    found = [];
    return results.replaceChildren(failed(t('guestSearchFailed'), run));
  }
  found = answer.tracks;
  $('.search-scroll').scrollTop = 0;
  if (!found.length) return results.replaceChildren(notice('search', t('noResult', text), t('noResultText')));
  results.replaceChildren(h('div', { class: 'rows' }, found.map((track) => row(track, { button: addButton(track) }))));
  renderButtons();
}

function addButton(track) {
  return h('button', { class: 'add', onclick: () => add(track) }, h('span'));
}

/** Each button says what became of its track. */
function renderButtons() {
  if (!results) return;
  const mine = new Set(state.mine.map((entry) => entry.track.id));
  const waiting = new Set(state.next.map((entry) => entry.track.id));
  for (const el of results.querySelectorAll('.row[data-track]')) {
    const { track: id } = el.dataset;
    const button = $('.add', el);
    const track = found.find((other) => other.id === id);
    const is = busy.has(id) ? 'adding' : state.track?.id === id ? 'playingNow' : mine.has(id) ? 'added' : waiting.has(id) ? 'inQueue' : 'add';
    if (button.dataset.is === is) continue;
    button.dataset.is = is;
    button.disabled = is !== 'add';
    button.replaceChildren(...[is === 'added' && icon('check'), is === 'adding' && h('i', { class: 'spinner' }), h('span', { text: t(is) })].filter(Boolean));
    button.setAttribute('aria-label', is === 'add' ? t('addLabel', track.title) : `${t(is)} : ${track.title}`);
  }
}

const SAID = { playing: ['isPlaying', 'music'], waiting: ['isWaiting', 'check'], full: ['isFull', 'wait'], failed: ['addFailed', 'alert'] };

async function add(track) {
  knock();
  input.blur();
  busy.add(track.id);
  render();
  renderButtons();
  const { added, slow, lost } = await link.add(track.id);
  busy.delete(track.id);
  render();
  renderButtons();
  if (lost) return;
  if (slow) return toast(t('slow'), 'wait');
  if (added !== 'yes') return toast(t(SAID[added]?.[0] ?? 'addFailed', state.limit), SAID[added]?.[1] ?? 'alert');
  const entry = state.mine.find((other) => other.track.id === track.id);
  toast(entry ? t('addedPlace', entry.place) : t('addedToast'));
}

let searching = false;

function openSearch() {
  if (searching) return;
  searching = true;
  search.hidden = false;
  party.inert = true;
  document.body.classList.add('searching');
  glide(search, 'translateY(40px)', { opacity: 0, time: 320 });
  // While the finger is still heard: the keyboard of an iPhone opens for nothing else.
  input.focus();
  history.pushState({ search: true }, '');
}

function closeSearch() {
  if (searching) history.back();
}

addEventListener('popstate', () => {
  if (!searching) return;
  searching = false;
  search.hidden = true;
  party.inert = false;
  document.body.classList.remove('searching');
});
addEventListener('keydown', (event) => { if (event.key === 'Escape') closeSearch(); });

// Before the party, and after

let gateShown = 'splash';
const logo = h('img', { src: '/icon.svg', alt: '' });

function scene(glyph, trying) {
  return h('div', { class: `scene${trying ? ' trying' : ''}`, 'aria-hidden': 'true' },
    h('div', { class: 'device' }, icon('guest')), h('div', { class: 'wire' }, h('i'), h('i'), h('i')),
    h('div', { class: 'device own' }, icon(glyph)));
}

function nameForm() {
  const field = h('input', { type: 'text', name: 'name', value: link.lastName(), maxlength: 20, autocomplete: 'given-name', autocapitalize: 'words', autocorrect: 'off', spellcheck: 'false', enterkeyhint: 'go' });
  return h('form', { onsubmit: (event) => { event.preventDefault(); knock(); field.blur(); link.enter(field.value); } },
    h('label', {}, t('yourName'), field), h('p', { class: 'small', text: t('yourNameNote') }),
    h('button', { type: 'submit', class: 'pill', text: t('enter') }));
}

const again = (text) => h('button', { class: 'pill', text: t(text), onclick() { knock(); link.retryNow(); } });
const GATES = {
  naming: ['party', 'guestWelcome', 'guestWelcomeText', nameForm],
  entering: ['party', 'entering', 'guestWelcomeText'],
  noParty: ['scan', 'noParty', 'noPartyText'],
  over: ['party', 'over', 'overText'],
  full: ['wait', 'partyFull', 'partyFullText', () => again('retry')],
  sentAway: ['unpaired', 'guestAway', 'guestAwayText'],
  busy: ['wait', 'busy', 'guestBusyText'],
  replaced: ['party', 'replaced', 'replacedText', () => again('resume')],
  unreachable: ['unreachable', 'guestUnreachable', 'guestUnreachableText', () => again('retry')],
};

/** Shows the screen `name` over everything; null for the party itself. */
function showGate(name) {
  if (name === gateShown) return;
  const before = gateShown;
  gateShown = name;
  party.hidden = name !== null;
  if (name !== null) closeSearch();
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
  const [glyph, title, text, foot] = GATES[name];
  const middle = h('div', { class: 'middle' }, scene(glyph, ['entering', 'unreachable'].includes(name)), h('h1', { text: t(title) }), h('p', { text: t(text) }));
  gate.replaceChildren(h('div', { class: 'brand' }, logo, h('span', { class: 'wordmark', text: 'DeezRust' })), middle, h('div', { class: 'foot' }, foot?.()));
  if (before !== null) middle.animate?.([{ opacity: 0, transform: 'translateY(14px)' }, { opacity: 1, transform: 'none' }], { duration: 420, easing: 'ease-out' });
}

let lostSince = null;
let lostTimer = 0;

function follows() {
  const { status } = link;
  const lost = ['lost', 'connecting', 'entering'].includes(status);
  if (!lost) { lostSince = null; clearTimeout(lostTimer); } else if (lostSince === null) {
    lostSince = performance.now();
    lostTimer = setTimeout(refresh, 1000);
  }
  const gone = lostSince === null ? 0 : performance.now() - lostSince;
  let news = null;
  let name = null;
  if (lost && gone > 7000) name = 'unreachable';
  else if (status in GATES) name = status;
  else if (!known) name = 'splash';
  else if (status === 'lost') news = gone > 900 ? 'reconnecting' : null;
  else if (!state.ready) news = 'notReady';
  showGate(name);
  document.body.classList.toggle('lost', news === 'reconnecting');
  if (news !== banner.dataset.news) {
    banner.dataset.news = news;
    banner.hidden = !news;
    banner.replaceChildren(...(news ? [news === 'notReady' ? icon('offline') : h('i', { class: 'spinner' }), h('span', { class: 'line', text: t(news) })] : []));
  }
}

function refresh() {
  follows();
  if (lostSince !== null) lostTimer = setTimeout(refresh, 1000);
}

document.title = `DeezRust · ${t('guestTitle')}`;
document.body.dataset.started = 'yes';
link.start({
  status: follows,
  async state({ t: _, position: ms, ...values }) {
    if (ms === undefined && 'playing' in values) ms = getPosition();
    Object.assign(state, values);
    if (ms !== undefined) position = { ms, at: performance.now() };
    // The first one waits for the letters.
    if (!known) await document.fonts.ready;
    known = true;
    render();
    follows();
  },
});
follows();

setInterval(() => { if (known && document.visibilityState === 'visible') tick(); }, 250);

// Two fingers, or two taps, do not zoom an app.
document.addEventListener('gesturestart', (event) => event.preventDefault());
document.addEventListener('contextmenu', (event) => { if (!event.target.closest('input')) event.preventDefault(); });
