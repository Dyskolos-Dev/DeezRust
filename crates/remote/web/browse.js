// The three tabs: library, search and queue, and the pages opened over them.
import { show } from './backdrop.js';
import { $, EASE, art, calm, failed, follow, glide, h, icon, iconButton, knock, notice, settle, sized, toast } from './dom.js';
import { ask, computer } from './link.js';
import { isLifted, lift, release } from './reorder.js';
import { actions, get } from './state.js';
import { t } from './texts.js';

const RECENT = 'deezrust.searches';
const FAVOURITES = { kind: 'favourites' };
let hooks = null;
let tabs = {};
let current = 'library';
/** Kept while the page lives: going back to a list shows it at once. */
let lists = new Map();
let library = null;

export function build(screens, bar, handlers) {
  hooks = handlers;
  lists = new Map();
  library = null;
  tabs = {};
  screens.replaceChildren();
  bar.replaceChildren();
  bar.setAttribute('role', 'tablist');
  for (const [name, glyph, label] of [['library', 'library', 'tabLibrary'], ['search', 'search', 'tabSearch'], ['queue', 'queue', 'tabQueue']]) {
    const pane = h('div', { class: 'tab', role: 'tabpanel', 'aria-label': t(label) });
    const button = h('button', { role: 'tab', 'aria-selected': 'false', onclick: () => select(name) }, icon(glyph), h('span', { text: t(label) }));
    tabs[name] = { pane, button, pages: [] };
    screens.append(pane);
    bar.append(button);
  }
  tabs.library.pane.append(libraryPage());
  tabs.search.pane.append(searchPage());
  tabs.queue.pane.append(queuePage());
  select(current);
  loadLibrary();
}

/** Goes to a tab; a second time, back to its start. */
export function select(name) {
  const tab = tabs[name];
  if (name === current && tab.pane.classList.contains('on')) {
    if (tab.pages.length) while (tab.pages.length) pop();
    else $('.scroll', tab.pane).scrollTo({ top: 0, behavior: calm() ? 'auto' : 'smooth' });
    return;
  }
  current = name;
  if (name === 'queue') renderQueue();
  for (const [other, { pane, button }] of Object.entries(tabs)) {
    pane.classList.toggle('on', other === name);
    pane.inert = other !== name;
    button.setAttribute('aria-selected', other === name);
  }
  hooks.moved();
}

export const depth = () => tabs[current]?.pages.length ?? 0;

/** A screen: what scrolls, under a bar that gets its title once the large one is gone. */
function page(title, content, { root = true, after = 60 } = {}) {
  const scroll = h('div', { class: 'scroll' }, content);
  const el = h('div', { class: `view ${root ? 'root' : 'pushed'}` }, scroll,
    h('div', { class: 'bar' },
      root ? h('div', { class: 'space' }) : iconButton('back', t('back'), () => pop()),
      h('div', { class: 'bar-title line', text: title }), h('div', { class: 'space' })));
  scroll.addEventListener('scroll', () => el.classList.toggle('scrolled', scroll.scrollTop > after), { passive: true });
  return el;
}

function push(el) {
  const tab = tabs[current];
  const under = tab.pane.lastElementChild;
  tab.pages.push(el);
  tab.pane.append(el);
  under.inert = true;
  glide(el, 'translateX(100%)', { time: 420 });
  if (!calm()) under.animate([{ transform: 'none' }, { transform: 'translateX(-24%)' }], { duration: 420, easing: EASE });
  hooks.moved();
}

/** Closes the page on top. */
export function pop() {
  const tab = tabs[current];
  const el = tab.pages.pop();
  if (!el) return;
  const under = el.previousElementSibling;
  under.inert = false;
  const gone = () => el.remove();
  if (calm()) gone();
  else {
    el.inert = true;
    const away = el.animate([{ transform: 'none' }, { transform: 'translateX(100%)' }], { duration: 360, easing: EASE, fill: 'forwards' });
    away.onfinish = gone;
    under.animate([{ transform: 'translateX(-24%)' }, { transform: 'none' }], { duration: 360, easing: EASE });
  }
  hooks.moved();
}

// Rows, cards and skeletons

const bones = (count, make) => Array.from({ length: count }, make);
const boneText = (width) => { const el = h('div', { class: 'bone text' }); el.style.width = `${width}%`; return el; };
const boneRow = (_, i) => h('div', { class: 'row', 'aria-hidden': 'true' }, h('div', { class: 'main' }, h('div', { class: 'bone square' }), h('div', { class: 'names' }, boneText(38 + (i * 17) % 34), boneText(22 + (i * 11) % 20))));
const boneCard = (kind) => () => h('div', { class: `card ${kind}`, 'aria-hidden': 'true' }, h('div', { class: 'bone square' }), h('div', { class: 'bone text' }), h('div', { class: 'bone text' }));

function trackRow(track, { tap, more, number }) {
  const beat = h('span', { class: 'beat' }, h('i'), h('i'), h('i'));
  const picture = art(track.cover, 160);
  picture.append(beat);
  const row = h('div', { class: 'row', 'data-track': track.id },
    h('button', { class: 'main', onclick: tap },
      number && h('span', { class: 'number', text: number }), picture,
      h('span', { class: 'names' },
        h('span', { class: 'title line', text: track.title }),
        h('span', { class: 'by' }, track.explicit && h('span', { class: 'badge', text: 'E', 'aria-label': t('explicit') }), h('span', { class: 'line', text: track.artists })))),
    more);
  return row;
}

const moreButton = (track, source) => iconButton('more', t('actionsFor', track.title), () => hooks.menu(track, source));

function listRow(track, source) {
  const tap = () => {
    knock();
    if (source) actions.startAt(source, track.id);
    else actions.start({ kind: 'track', id: track.id });
  };
  return trackRow(track, { tap, more: moreButton(track, source) });
}

const GLYPHS = { album: 'album', playlist: 'playlist', artist: 'artist' };

function card(item, kind) {
  const by = kind === 'playlist' ? t('trackCount', item.count) : item.by;
  return h('button', { class: `card ${kind}`, onclick: () => openDetail(item, kind) },
    art(item.cover, 264, { round: kind === 'artist', glyph: GLYPHS[kind] }),
    h('span', { class: 'title line', text: item.title }), by && h('span', { class: 'by line', text: by }));
}

function shelf(title, items, kind) {
  if (!items.length) return null;
  const all = h('button', { class: 'text-button', text: t('seeAll'), 'aria-label': `${t('seeAll')} : ${title}`, onclick: () => openAll(title, items, kind) });
  return h('section', {}, h('div', { class: 'section-head wide' }, h('h2', { text: title }), items.length > 3 && all),
    h('div', { class: 'shelf' }, items.slice(0, 20).map((item) => card(item, kind))));
}

const boneShelf = (title, kind) => h('section', {}, h('div', { class: 'section-head wide' }, h('h2', { text: title })), h('div', { class: 'shelf' }, bones(4, boneCard(kind))));

function openAll(title, items, kind) {
  push(page(title, [h('div', { class: 'wide' }, h('h1', { class: 'large title-under-bar', text: title })), h('div', { class: 'grid wide' }, items.map((item) => card(item, kind)))], { root: false }));
}

// Library

let shelves = null;

function libraryPage() {
  shelves = h('div');
  const chip = h('button', { class: 'chip', 'aria-label': t('remoteOf', computer), onclick: () => hooks.device() },
    h('span', { class: 'inside' }, h('i', { class: 'dot' }), h('span', { class: 'line', text: computer }), icon('phone')));
  const start = (source) => () => { knock(); actions.start(source); hooks.play(); };
  return page('DeezRust', [
    h('div', { class: 'wide' },
      h('header', { class: 'head' }, h('div', { class: 'brand wordmark' }, h('img', { src: '/icon.svg', alt: '' }), h('h1', { class: 'wordmark brand-name', text: 'DeezRust' })), chip),
      h('button', { class: 'flow', 'aria-label': t('startFlow'), onclick: start({ kind: 'flow' }) },
        h('span', { class: 'drift' }), h('span', { class: 'shade' }),
        h('span', { class: 'label' }, h('b', { text: 'Flow' }), h('span', { text: t('flowText') })),
        h('span', { class: 'round-play' }, icon('play', 'solid'))),
      h('button', { class: 'loved', onclick: () => openDetail({ title: t('favourites') }, 'favourites') },
        h('span', { class: 'tile' }, icon('heart')),
        h('span', { class: 'names' }, h('b', { text: t('favourites') }), h('span', { text: t('favouritesText') })), icon('forward'))),
    shelves,
  ]);
}

async function loadLibrary() {
  const place = shelves;
  if (!library) place.replaceChildren(boneShelf(t('playlists'), 'playlist'), boneShelf(t('albums'), 'album'), boneShelf(t('artists'), 'artist'));
  const answer = await ask({ t: 'library' });
  if (place !== shelves) return;
  if (answer.failed !== undefined) {
    if (!library) place.replaceChildren(failed(answer.failed, loadLibrary));
    return;
  }
  // The same again: nothing moves, nothing blinks.
  const text = JSON.stringify([answer.playlists, answer.albums, answer.artists]);
  if (text === library) return;
  library = text;
  const { playlists, albums, artists } = answer;
  const found = [shelf(t('playlists'), playlists, 'playlist'), shelf(t('albums'), albums, 'album'), shelf(t('artists'), artists, 'artist')].filter(Boolean);
  place.replaceChildren(...(found.length ? found : [notice('library', t('libraryEmpty'), t('libraryEmptyText'))]));
}

/** Back after a while: the library may have changed, and what failed can be asked again. */
export function refresh() {
  if (shelves) loadLibrary();
}

// An album, a playlist, an artist's top tracks, the favourites

function openDetail(item, kind) {
  const source = kind === 'favourites' ? FAVOURITES : { kind, id: item.id };
  const loved = kind === 'favourites';
  const glow = h('div', { class: 'backdrop' });
  const about = h('p');
  const list = h('div', { class: 'rows' });
  const picture = loved ? h('div', { class: 'art tile' }, icon('heart')) : art(sized(item.cover, 264), 500, { round: kind === 'artist', glyph: GLYPHS[kind], eager: true });
  const run = (shuffle) => () => {
    knock();
    if (shuffle !== get('shuffle')) actions.shuffle();
    actions.start(source);
    hooks.play();
  };
  const buttons = h('div', { class: 'buttons' },
    h('button', { class: 'pill', onclick: run(false) }, icon('play', 'solid'), h('span', { text: t('play') })),
    h('button', { class: 'pill quiet', onclick: run(true) }, icon('shuffle'), h('span', { text: t('shuffled') })),
    iconButton('more', t('actionsFor', item.title), () => hooks.listMenu(item.title, loved ? h('span', { class: 'tile' }, icon('heart')) : art(item.cover, 264, { round: kind === 'artist', glyph: GLYPHS[kind], eager: true }), source, about.textContent), 'quiet'));
  const label = { album: t('album'), playlist: t('playlist'), artist: t('artist') }[kind];
  about.textContent = [label, item.by].filter(Boolean).join(' · ');
  const el = page(item.title, [
    h('div', { class: 'glow' }, glow),
    h('div', { class: 'hero wide' }, picture, h('h1', { text: item.title }), about, buttons), list,
  ], { root: false, after: 250 });
  el.classList.add('detail');
  show(item.cover ?? null, null, glow);

  const fill = ({ tracks, total }) => {
    const minutes = Math.round(tracks.reduce((sum, track) => sum + track.secs, 0) / 60);
    const count = kind === 'artist' ? t('topTracks') : t('trackCount', total);
    about.textContent = [kind === 'album' && item.by, kind === 'playlist' && item.by, count, tracks.length === total && total > 0 && kind !== 'artist' && t('minutes', minutes)].filter(Boolean).join(' · ');
    buttons.querySelectorAll('button').forEach((button) => { button.disabled = !tracks.length; });
    list.replaceChildren(...tracks.map((track) => listRow(track, source)));
    if (!tracks.length) list.append(h('p', { class: 'note', text: t('listEmpty') }));
    if (tracks.length < total) list.append(h('p', { class: 'note', text: t('firstOnly', tracks.length) }));
    mark();
  };
  const key = JSON.stringify(source);
  const load = async () => {
    const before = lists.get(key);
    if (before) fill(before);
    else list.replaceChildren(...bones(8, boneRow));
    const answer = await ask({ t: 'tracks', source });
    if (answer.failed !== undefined) {
      if (!before) list.replaceChildren(failed(answer.failed, load));
      return;
    }
    const text = JSON.stringify(answer.tracks);
    if (before?.text === text) return;
    lists.set(key, { ...answer, text });
    fill(answer);
  };
  push(el);
  load();
}

// Search

function recent(add) {
  let searches = [];
  try {
    const kept = JSON.parse(localStorage.getItem(RECENT));
    if (Array.isArray(kept)) searches = kept.filter((s) => typeof s === 'string');
    if (add === null) searches = [];
    else if (add) searches = [add, ...searches.filter((s) => s.toLowerCase() !== add.toLowerCase())].slice(0, 8);
    if (add !== undefined) localStorage.setItem(RECENT, JSON.stringify(searches));
  } catch {
    // Private browsing: nothing is remembered.
  }
  return searches;
}

function searchPage() {
  const input = h('input', { type: 'search', placeholder: t('searchHint'), 'aria-label': t('tabSearch'), autocomplete: 'off', autocapitalize: 'off', autocorrect: 'off', spellcheck: 'false', enterkeyhint: 'search', maxlength: 200 });
  const clear = iconButton('close', t('clear'), () => { input.value = ''; changed(); input.focus(); });
  clear.hidden = true;
  const results = h('div', { class: 'results' });
  let timer = 0;
  let asked = '';

  const idle = () => {
    const searches = recent();
    results.classList.remove('old');
    if (!searches.length) return results.replaceChildren(notice('search', t('searchTitle'), t('searchText')));
    const again = (text) => h('div', { class: 'row' }, h('button', { class: 'main', onclick: () => { input.value = text; changed(0); } }, icon('clock'), h('span', { class: 'line', text })));
    results.replaceChildren(h('div', { class: 'section-head wide' }, h('h2', { text: t('recent') }), h('button', { class: 'text-button', text: t('clearRecent'), onclick: () => { recent(null); idle(); } })),
      h('div', { class: 'recent' }, searches.map(again)));
  };
  const run = async () => {
    const text = input.value.trim();
    if (!text || text === asked) return;
    const first = !results.querySelector('.found');
    asked = text;
    if (first) results.replaceChildren(h('div', { class: 'section-head wide' }, h('h2', { text: t('tracks') })), ...bones(6, boneRow));
    else results.classList.add('old');
    const answer = await ask({ t: 'search', text });
    if (asked !== text) return;
    results.classList.remove('old');
    if (answer.failed !== undefined) {
      asked = '';
      return results.replaceChildren(failed(answer.failed, run));
    }
    recent(text);
    $('.scroll', tabs.search.pane).scrollTop = 0;
    results.replaceChildren(...found(answer, text));
    mark();
  };
  const changed = (wait = 320) => {
    clear.hidden = !input.value;
    clearTimeout(timer);
    if (!input.value.trim()) { asked = ''; return idle(); }
    timer = setTimeout(run, wait);
  };
  input.addEventListener('input', () => changed());
  const form = h('form', { role: 'search', onsubmit: (event) => { event.preventDefault(); input.blur(); changed(0); } },
    h('div', { class: 'field' }, icon('search'), input, clear));
  // A finger on the results puts the keyboard away.
  results.addEventListener('touchmove', () => input.blur(), { passive: true });
  idle();
  return page(t('tabSearch'), [h('div', { class: 'wide' }, h('div', { class: 'head' }, h('h1', { class: 'large', text: t('tabSearch') })), form), results]);
}

function found({ tracks, albums, artists, playlists }, text) {
  const parts = [];
  if (tracks.length) {
    const list = h('div', { class: 'rows' }, tracks.slice(0, 5).map((track) => listRow(track)));
    const more = h('button', { class: 'text-button', text: t('seeAll'), 'aria-label': t('moreTracks'), onclick: () => {
      push(page(t('tracks'), [h('div', { class: 'wide' }, h('h1', { class: 'large title-under-bar', text: t('tracks') })), h('div', { class: 'rows' }, tracks.map((track) => listRow(track)))], { root: false }));
      mark();
    } });
    parts.push(h('section', { class: 'found' }, h('div', { class: 'section-head wide' }, h('h2', { text: t('tracks') }), tracks.length > 5 && more), list));
  }
  parts.push(shelf(t('artists'), artists, 'artist'), shelf(t('albums'), albums, 'album'), shelf(t('playlists'), playlists, 'playlist'));
  const shown = parts.filter(Boolean);
  if (shown.length) shown[0].classList.add('found');
  return shown.length ? shown : [notice('search', t('noResult', text), t('noResultText'))];
}

// The queue

let queueList = null;
let queueShown = '';
/** The party, while there is one. */
let partyChip = null;
/** The rows, by the name of their entry: the ones that stay are moved, not made again. */
let rows = new Map();
let withPast = false;
/**
 * A finger is on the list: drawn again under it, the row it is on would not hear the rest. It
 * scrolls, or leaves, soon enough.
 */
let pressed = false;

for (const name of ['pointerup', 'pointercancel']) {
  addEventListener(name, (event) => {
    if (!pressed || !event.isPrimary) return;
    pressed = false;
    // After the tap, which comes next.
    setTimeout(renderQueue);
  });
}

function queuePage() {
  queueList = h('div', { class: 'queue' });
  pressed = false;
  queueList.addEventListener('pointerdown', (event) => { if (event.isPrimary) pressed = true; });
  queueShown = '';
  rows = new Map();
  partyChip = h('button', { class: 'chip', hidden: true, onclick: () => hooks.party() },
    h('span', { class: 'inside party' }, icon('party'), h('span', { class: 'line' })));
  return page(t('tabQueue'), [h('div', { class: 'wide' }, h('div', { class: 'head' }, h('h1', { class: 'large', text: t('tabQueue') }), partyChip)), queueList]);
}

/** A row of the queue. Its number is on it, for it changes with what comes before. */
function queueRow(track) {
  const tap = () => { knock(); if (el.index === get('index')) hooks.play(); else actions.jump(el.index, track.id); };
  const remove = async () => { if (await actions.remove(el.index, track.id)) toast(t('removed')); };
  const open = () => hooks.queueMenu(el);
  const row = trackRow(track, { tap, more: [
    iconButton('more', t('actionsFor', track.title), open),
    // A tap, or a screen reader, finds "move up" and "move down" in the menu.
    iconButton('handle', t('move', track.title), open, 'handle'),
  ] });
  const by = h('span', { class: 'guest', hidden: true }, icon('guest'), h('span', { class: 'line' }));
  row.querySelector('.by').append(by);
  const el = h('li', {}, h('div', { class: 'under', 'aria-hidden': 'true' }, h('span', { text: t('removeShort') }), icon('close')), row);
  el.track = track;
  /** The guest who added it, if one did. */
  el.sign = (name) => {
    el.track = { ...track, by: name };
    by.hidden = !name;
    by.lastChild.textContent = name ?? '';
    by.setAttribute('aria-label', name ? t('addedBy', name) : '');
  };
  let held = null;
  let pulled = 0;
  const move = (x, time) => {
    pulled = x;
    row.style.transition = time && !calm() ? `transform ${time}ms ${EASE}` : 'none';
    row.style.transform = x ? `translateX(${x}px)` : '';
    if (x) el.classList.add('pulled');
  };
  follow(row, {
    begin(direction, { dx, dy }, { y, target }) {
      if (direction === 'y') held = target.closest('.handle') && lift(el, y + dy, { asked: (above) => reordered(el, above), dropped: (above) => dropped(el, above) });
      return direction === 'y' ? Boolean(held) : dx < 0 && !isLifted();
    },
    move({ dx, y }) {
      if (held) held.move(y);
      else move(Math.min(dx, 0), 0);
    },
    end({ dx, vx, cancelled }) {
      if (held) { held.drop(cancelled); held = null; return; }
      const width = row.offsetWidth;
      if (dx < -width * 0.4 || vx < -0.6) {
        const time = settle(width + dx, vx);
        knock();
        move(-width, time);
        setTimeout(remove, calm() ? 0 : time * 0.7);
        // DeezRust may not agree.
        setTimeout(() => { if (el.isConnected) move(0, 200); }, 3200);
      } else {
        move(0, settle(pulled, vx));
        setTimeout(() => { if (!pulled) el.classList.remove('pulled'); }, 460);
      }
    },
  });
  return el;
}

/** The row `el` was let go under the row `above`, or at the top. */
function reordered(el, above) {
  const to = above ? { after: { index: above.index, track: above.track.id } } : 'next';
  knock();
  actions.place(el.index, el.track.id, to);
}

/** It rests there. Of two rows of the same track, each keeps its own place on the screen. */
function dropped(el, above) {
  if (above !== undefined) {
    const list = [...rows.values()].filter((row) => row !== el);
    const at = above ? list.indexOf(above) + 1 : list.findIndex((row) => row.parentElement === el.parentElement);
    list.splice(at, 0, el);
    rows = new Map();
    const named = namer();
    for (const row of list) {
      row.dataset.name = named(row.track.id);
      rows.set(row.dataset.name, row);
    }
  }
  queueShown = '';
  renderQueue();
}

/** Names the entries: the same track may come several times. */
function namer() {
  const seen = new Map();
  return (id) => { const n = (seen.get(id) ?? 0) + 1; seen.set(id, n); return `${id} ${n}`; };
}

function renderQueue() {
  if (isLifted() || pressed || !queueList) return;
  const { start, total, tracks } = get('queue');
  const index = get('index');
  const key = `${start} ${total} ${index} ${withPast} ${tracks.map((track) => `${track.id} ${track.by ?? ''}`).join()}`;
  if (key === queueShown) return;
  queueShown = key;
  if (!tracks.length) return queueList.replaceChildren(notice('queue', t('queueEmpty'), t('queueEmptyText'), { text: t('startFlow'), icon: 'play', run: () => actions.start({ kind: 'flow' }) }));
  // Each row keeps its place on the screen, then moves to its new one.
  const nameOf = namer();
  const before = new Map([...queueList.querySelectorAll('li')].map((el) => [el.dataset.name, el.getBoundingClientRect().top]));
  const at = index === null ? -1 : index - start;
  const past = [];
  const next = [];
  let now = null;
  const old = rows;
  rows = new Map();
  tracks.forEach((track, i) => {
    const name = nameOf(track.id);
    const known = old.get(name);
    // A row on its way out goes, even if the same track comes again further down.
    const row = known && !known.classList.contains('pulled') ? known : queueRow(track);
    rows.set(name, row);
    row.dataset.name = name;
    row.index = start + i;
    row.sign(track.by);
    row.classList.toggle('past', i < at);
    if (i < at) past.push(row);
    else if (i === at) now = row;
    else next.push(row);
  });
  const played = start + past.length;
  const toggle = played > 0 && h('button', { class: 'text-button wide', text: t('previousTracks', played), 'aria-expanded': String(withPast), onclick: () => { withPast = !withPast; renderQueue(); } });
  const rest = total - start - tracks.length;
  queueList.replaceChildren(...[
    toggle, withPast && past.length && h('ul', {}, past),
    now && h('div', { class: 'section-head wide' }, h('h2', { text: t('nowPlaying') })), now && h('ul', { class: 'now' }, now),
    next.length && h('div', { class: 'section-head wide' }, h('h2', { text: t('upNext') }), h('button', { class: 'text-button', text: t('clearQueue'), 'aria-label': t('clearAsk'), onclick: () => hooks.askClear() })), next.length && h('ul', {}, next),
    rest > 0 && h('p', { class: 'note', text: t('andMore', rest) }),
  ].filter(Boolean));
  release(rows.values());
  mark();
  if (current !== 'queue' || calm() || !before.size) return;
  for (const el of queueList.querySelectorAll('li')) {
    const { top } = el.getBoundingClientRect();
    if (top > innerHeight + 200) break;
    const from = before.get(el.dataset.name);
    if (from === undefined) glide(el, 'translateY(14px)', { opacity: 0 });
    else if (Math.abs(from - top) > 1) glide(el, `translateY(${from - top}px)`);
  }
}

/** Marks the track playing in every list. */
function mark() {
  const id = get('track')?.id;
  for (const row of document.querySelectorAll('.row.playing')) if (row.dataset.track !== id) row.classList.remove('playing');
  if (!id) return;
  for (const row of document.querySelectorAll(`.row[data-track="${CSS.escape(id)}"]`)) row.classList.add('playing');
  // In the queue, the same track may come twice: only one is playing.
  for (const row of queueList.querySelectorAll('li:not(.now li) .row.playing')) row.classList.remove('playing');
}

let marked = null;

let late = 0;

/** `covered`: the player is over the lists. */
export function render(covered) {
  document.body.classList.toggle('is-playing', get('playing') && get('track') !== null);
  const party = get('party');
  partyChip.hidden = !party;
  if (party) partyChip.querySelector('.line').textContent = t('guestCount', party.guests.filter((guest) => guest.here).length);
  clearTimeout(late);
  // Out of sight, it waits for the covers to have finished moving.
  if (current === 'queue' && !covered) renderQueue();
  else late = setTimeout(renderQueue, 700);
  const id = get('track')?.id;
  if (id !== marked) { marked = id; mark(); }
}

