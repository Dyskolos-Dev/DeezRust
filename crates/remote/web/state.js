// What DeezRust shows, and what the finger just asked for and DeezRust has not answered yet.
import { toast } from './dom.js';
import { ask, send, status } from './link.js';
import { t } from './texts.js';

const server = {
  track: null, favourite: false, playing: false, duration: 0, volume: 0, muted: false,
  shuffle: false, repeat: 'off', queue: { start: 0, total: 0, tracks: [] }, index: null,
  accent: null, signedIn: true, online: true, language: null, party: null,
};
/** Held for a moment: name → {value, timer}. */
const held = new Map();
/** The changes to the queue that DeezRust has not answered: shown over the queue it told. */
const edits = new Set();
/** The queue and the index with them; null when it has to be made again. */
let edited = null;
let watchers = [];
let position = { ms: 0, at: performance.now() };
/** Runs out when DeezRust did not follow a seek. */
let doubt = 0;
let known = false;

export const isKnown = () => known;

/** `run` is called after each change. */
export const watch = (run) => { watchers.push(run); };
const changed = () => watchers.forEach((run) => run());

/** Each change finds its entry again, or leaves the queue alone: it may be in there already. */
function seen() {
  if (!edited) {
    edited = { queue: server.queue, index: server.index };
    for (const edit of edits) edited = edit(edited) || edited;
  }
  return edited;
}

export function get(name) {
  if (held.has(name)) return held.get(name).value;
  return name === 'queue' || name === 'index' ? seen()[name] : server[name];
}

/** Volumes come back rounded; tracks, as other objects. */
function same(a, b) {
  if (typeof a === 'number' && typeof b === 'number') return Math.abs(a - b) <= 6;
  return a === b || (a?.id !== undefined && a.id === b?.id);
}

/** Shows `values` at once; DeezRust has `time` milliseconds to agree, or they are taken back. */
export function hold(values, time = 2500) {
  for (const [name, value] of Object.entries(values)) {
    clearTimeout(held.get(name)?.timer);
    const timer = setTimeout(() => { held.delete(name); changed(); }, time);
    held.set(name, { value, timer });
  }
  changed();
}

/** What changed, from DeezRust. */
export function receive({ t: _, position: ms, ...values }) {
  known = true;
  Object.assign(server, values);
  if (values.queue || 'party' in values) server.queue = signed(server.queue);
  edited = null;
  for (const name of Object.keys(values)) {
    if (held.has(name) && same(held.get(name).value, server[name])) {
      clearTimeout(held.get(name).timer);
      held.delete(name);
    }
  }
  if (ms !== undefined) {
    setPosition(ms);
  } else if ('playing' in values) {
    setPosition(getPosition(!values.playing));
  }
  changed();
}

/** The queue with the name of the guest who added each track: it follows the track from here on. */
function signed(queue) {
  const { asked = [], guests = [] } = server.party ?? {};
  const names = new Map(guests.map((guest) => [guest.id, guest.name]));
  const by = new Map(asked.map(([index, id]) => [index, names.get(id)]));
  return { ...queue, tracks: queue.tracks.map((track, i) => ({ ...track, by: by.get(queue.start + i) ?? null })) };
}

function setPosition(ms) {
  clearTimeout(doubt);
  position = { ms, at: performance.now() };
}

/** Where the track is now: it moves by itself between two news. */
export function getPosition(moving = get('playing')) {
  const ms = position.ms + (moving ? performance.now() - position.at : 0);
  const duration = get('duration');
  return Math.max(0, duration ? Math.min(ms, duration) : ms);
}

/** The queue as it is numbered in DeezRust: the entry `index`, if we have it. */
export function entry(index) {
  const { start, tracks } = get('queue');
  return tracks[index - start] ?? null;
}

const isThere = ({ start, tracks }, index, id) => tracks[index - start]?.id === id;

/**
 * Changes the queue: `edit` makes the one to show, or null when it does not apply; `message` asks
 * DeezRust, which knows better. When it refuses, everything is back where it was.
 */
async function change(message, edit) {
  const now = { queue: get('queue'), index: get('index') };
  const next = edit(now);
  if (!next || status !== 'on') return false;
  // A jump DeezRust has not told yet is numbered as before.
  if (held.has('index')) held.get('index').value = next.index;
  edits.add(edit);
  edited = null;
  const answer = ask(message);
  changed();
  const { done } = await answer;
  edits.delete(edit);
  edited = null;
  changed();
  if (!done && status === 'on') toast(t('queueChanged'), 'alert');
  return Boolean(done);
}

/** The queue with the entry `index` elsewhere: see `Place` in src/api.rs. */
function placed({ queue, index: playing }, index, id, to) {
  const { start, total, tracks } = queue;
  if (index === playing || !isThere(queue, index, id)) return null;
  if (to.after && !isThere(queue, to.after.index, to.after.track)) return null;
  const first = playing === null ? 0 : playing + 1;
  const gap = to === 'next' ? first : to === 'last' ? total : Math.max(to.after.index + 1, first);
  const at = index < gap ? gap - 1 : gap;
  const list = [...tracks];
  const [track] = list.splice(index - start, 1);
  // Beyond what we have of it, it is out of sight.
  if (at - start <= list.length && (at < total - 1 || start + tracks.length === total)) list.splice(at - start, 0, track);
  const moved = playing === null ? null : playing - (index < playing ? 1 : 0) + (at < playing ? 1 : 0);
  return { queue: { start, total, tracks: list }, index: moved };
}

export const actions = {
  toggle() {
    const playing = !get('playing');
    setPosition(getPosition(!playing));
    if (send({ t: playing ? 'play' : 'pause' })) hold({ playing });
  },
  seek(ms) {
    const before = getPosition();
    if (!send({ t: 'seek', ms: Math.round(ms) })) return;
    setPosition(ms);
    // DeezRust tells where it is: if it does not, it did not move.
    doubt = setTimeout(() => { setPosition(before + 2500); changed(); }, 2500);
    changed();
  },
  volume(value) {
    if (send({ t: 'volume', value: value / 1000 })) hold({ volume: value, muted: false });
  },
  mute() {
    const muted = !get('muted');
    if (send({ t: 'muted', on: muted })) hold({ muted });
  },
  shuffle() {
    const shuffle = !get('shuffle');
    if (send({ t: 'shuffle', on: shuffle })) hold({ shuffle });
  },
  repeat() {
    const repeat = { off: 'all', all: 'one', one: 'off' }[get('repeat')];
    if (send({ t: 'repeat', mode: repeat })) hold({ repeat });
  },
  favourite() {
    const track = get('track');
    const favourite = !get('favourite');
    if (track && send({ t: 'favourite', track: track.id, on: favourite })) hold({ favourite });
  },
  /** Moves to the entry `index`, that `message` asks for. */
  move(index, message) {
    const track = entry(index);
    if (!send(message)) return false;
    if (track) {
      setPosition(0);
      clearTimeout(held.get('favourite')?.timer);
      held.delete('favourite');
      hold({ track, index, duration: track.secs * 1000, playing: true });
    }
    return true;
  },
  /** `id`: the track that was shown there. */
  jump(index, id = entry(index)?.id) {
    const track = entry(index);
    return track !== null && track.id === id && actions.move(index, { t: 'jump', index, track: track.id });
  },
  next() {
    return actions.move((get('index') ?? -1) + 1, { t: 'next' });
  },
  previous() {
    const index = get('index');
    // After three seconds, DeezRust takes the track from its start.
    if (getPosition() > 3000 || !index) {
      if (send({ t: 'previous' })) { setPosition(0); changed(); }
      return true;
    }
    return actions.move(index - 1, { t: 'previous' });
  },
  // These resolve with whether it was done.
  remove(index, id) {
    return change({ t: 'remove', index, track: id }, ({ queue, index: at }) => isThere(queue, index, id) && {
      queue: { start: queue.start, total: queue.total - 1, tracks: queue.tracks.filter((_, i) => i !== index - queue.start) },
      index: at !== null && index < at ? at - 1 : at,
    });
  },
  /** `to`: 'next', 'last', or `{after: {index, track}}`. */
  place: (index, id, to) => change({ t: 'place', index, track: id, to }, (now) => placed(now, index, id, to)),
  clear() {
    const { total } = get('queue');
    const index = get('index');
    const playing = index === null ? null : { index, track: entry(index)?.id };
    return change({ t: 'clear', playing, total }, ({ queue, index: at }) => at === index && queue.total === total && {
      queue: { start: queue.start, total: at === null ? 0 : at + 1, tracks: at === null ? [] : queue.tracks.slice(0, at + 1 - queue.start) }, index: at,
    });
  },
  addAll: async (source, next) => Boolean((await ask({ t: 'addAll', source, next })).done),
  start: (source) => send({ t: 'start', source }),
  startAt: (source, track) => send({ t: 'startAt', source, track }),
  playNext: (track) => send({ t: 'playNext', track }),
  enqueue: (track) => send({ t: 'enqueue', track }),
};
