// What DeezRust shows, and what the finger just asked for and DeezRust has not answered yet.
import { send } from './link.js';

const server = {
  track: null, favourite: false, playing: false, duration: 0, volume: 0, muted: false,
  shuffle: false, repeat: 'off', queue: { start: 0, total: 0, tracks: [] }, index: null,
  accent: null, signedIn: true, online: true, language: null,
};
/** Held for a moment: name → {value, timer}. */
const held = new Map();
let watchers = [];
let position = { ms: 0, at: performance.now() };
/** Runs out when DeezRust did not follow a seek. */
let doubt = 0;
let known = false;

export const isKnown = () => known;

/** `run` is called after each change. */
export const watch = (run) => { watchers.push(run); };
const changed = () => watchers.forEach((run) => run());

export const get = (name) => (held.has(name) ? held.get(name).value : server[name]);

/** Volumes come back rounded; tracks and queues, as other objects. */
function same(a, b) {
  if (typeof a === 'number' && typeof b === 'number') return Math.abs(a - b) <= 6;
  const alike = (name) => a?.[name] !== undefined && a[name] === b?.[name];
  return a === b || alike('id') || alike('total');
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
  jump(index) {
    const track = entry(index);
    return track !== null && actions.move(index, { t: 'jump', index, track: track.id });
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
  remove(index) {
    const track = entry(index);
    if (!track || !send({ t: 'remove', index, track: track.id })) return false;
    const { start, total, tracks } = get('queue');
    const queue = { start, total: total - 1, tracks: tracks.filter((_, i) => i !== index - start) };
    const at = get('index');
    hold({ queue, index: at !== null && index < at ? at - 1 : at });
    return true;
  },
  start: (source) => send({ t: 'start', source }),
  startAt: (source, track) => send({ t: 'startAt', source, track }),
  playNext: (track) => send({ t: 'playNext', track }),
  enqueue: (track) => send({ t: 'enqueue', track }),
};
