// The connection of a guest: coming in with the code of the party, coming back by itself, and the
// three things a guest may ask. It shares nothing with the one of the remote (link.js), whose
// secret, if this phone has one, is neither read nor touched here.
import { guestProof, partyProof, uncoverGuest, unhex } from './crypto.js';

const KEPT = 'deezrust.party';
const NAME = 'deezrust.guest';
const CODE = /^#([0-9a-hjkmnp-tv-z]{26})$/;
const BUILD = document.querySelector('meta[name=build]').content;
/** Waits between two tries, in milliseconds; the last one goes on. */
const WAITS = [0, 400, 1000, 2000, 3000, 5000];
/** Without any news for this long, on a page being looked at, the connection is dead. */
const PING = 8000;
const PONG = 3500;

let kept = read();
/** The code of the party, until we are in. */
let code = CODE.exec(location.hash)?.[1] ?? null;
let name = null;
let socket = null;
let attempts = 0;
let retry = 0;
let silence = 0;
let nonce = null;
let questions = new Map();
let lastQuestion = 0;
let handler = { status() {}, state() {} };

/**
 * 'connecting', 'on', 'lost', 'naming' (who comes in?), 'entering', or why it stopped: 'noParty',
 * 'over', 'full', 'sentAway', 'busy', 'replaced'.
 */
export let status = 'connecting';

function read() {
  try {
    const { guest, secret } = JSON.parse(localStorage.getItem(KEPT));
    return guest && /^[0-9a-f]{64}$/.test(secret) ? { guest, secret } : null;
  } catch {
    return null;
  }
}

/** False when this browser keeps nothing. */
function keep(value) {
  kept = value;
  try {
    if (value) localStorage.setItem(KEPT, JSON.stringify(value));
    else localStorage.removeItem(KEPT);
    return true;
  } catch {
    return false;
  }
}

/** The name given last time. */
export function lastName() {
  try {
    return localStorage.getItem(NAME) ?? '';
  } catch {
    return '';
  }
}

function become(next) {
  if (next === status) return;
  status = next;
  handler.status(next);
}

export function start(handlers) {
  handler = handlers;
  addEventListener('hashchange', () => {
    const found = CODE.exec(location.hash)?.[1];
    if (!found) return;
    code = found;
    if (status !== 'on') begin();
  });
  // A phone wakes up with a connection that looks open, and is dead.
  const wake = () => { if (document.visibilityState === 'visible') check(); };
  document.addEventListener('visibilitychange', wake);
  addEventListener('pageshow', wake);
  addEventListener('online', wake);
  setInterval(() => { if (status === 'on' && document.visibilityState === 'visible') ping(PONG); }, PING);
  begin();
}

function begin() {
  attempts = 0;
  if (kept) {
    become('connecting');
    return connect();
  }
  drop();
  become(code ? 'naming' : 'noParty');
}

/** Comes in, under this name or without one. */
export function enter(given) {
  name = given.trim();
  try {
    localStorage.setItem(NAME, name);
  } catch {
    // Private browsing: asked again next time.
  }
  attempts = 0;
  become('entering');
  connect();
}

function check() {
  if (status === 'on') return ping(2000);
  if (!socket && ['lost', 'connecting', 'entering'].includes(status)) retryNow();
}

export function retryNow() {
  attempts = 0;
  if (status === 'replaced' || status === 'full') return kept ? begin() : enter(name ?? '');
  connect();
}

function ping(patience) {
  if (!send({ t: 'ping' })) return;
  clearTimeout(silence);
  silence = setTimeout(lose, patience);
}

function drop() {
  clearTimeout(retry);
  clearTimeout(silence);
  for (const answer of questions.values()) answer({ lost: true });
  questions = new Map();
  if (!socket) return;
  socket.onopen = socket.onmessage = socket.onclose = null;
  socket.close();
  socket = null;
}

/** The connection is gone: come back. */
function lose() {
  drop();
  if (status === 'on') attempts = 0;
  if (status !== 'entering') become('lost');
  retry = setTimeout(connect, WAITS[Math.min(attempts, WAITS.length - 1)]);
  attempts += 1;
}

function stop(why) {
  drop();
  become(why);
}

function connect() {
  drop();
  socket = new WebSocket(`ws://${location.host}/ws`);
  socket.onclose = lose;
  socket.onmessage = (event) => receive(JSON.parse(event.data));
  // An address where nobody answers would keep us waiting for minutes.
  silence = setTimeout(lose, 5000);
}

function receive(message) {
  clearTimeout(silence);
  switch (message.t) {
    case 'challenge':
      // Before anything else: after an update, the rest may not be said the same way.
      if (message.build !== BUILD && renew(message.build)) return;
      nonce = unhex(message.nonce);
      if (kept) send({ t: 'guestBack', guest: kept.guest, proof: guestProof(kept.secret, nonce) });
      else send({ t: 'guest', proof: partyProof(code, nonce), name: name ?? '' });
      silence = setTimeout(lose, 5000);
      break;
    case 'joined':
      // Without a storage, the code stays in the address: it is the only way back after a reload.
      if (keep({ guest: message.guest, secret: uncoverGuest(code, nonce, message.secret) })) forgetCode();
      break;
    case 'refused':
      refused(message.why);
      break;
    case 'state':
      attempts = 0;
      if (read()) forgetCode();
      handler.state(message);
      become('on');
      break;
    case 'over':
      keep(null);
      forgetCode();
      stop('over');
      break;
    case 'sentAway':
      keep(null);
      stop('sentAway');
      break;
    case 'replaced':
      stop('replaced');
      break;
    case 'answer':
      questions.get(message.id)?.(message);
      questions.delete(message.id);
      break;
  }
}

function refused(why) {
  if (why === 'busy') {
    const before = status;
    stop('busy');
    retry = setTimeout(() => (before === 'entering' ? enter(name) : begin()), 61_000);
  } else if (why === 'full') {
    stop('full');
  } else if (why === 'over' && kept && code) {
    // The code of another party: this phone was at the one before.
    keep(null);
    begin();
  } else {
    if (why === 'over') keep(null);
    stop(why === 'over' ? 'over' : 'sentAway');
  }
}

function forgetCode() {
  code = null;
  if (location.hash) history.replaceState(history.state, '', location.pathname);
}

/** DeezRust was updated: so must this page be. Once only for each version. */
function renew(build) {
  try {
    if (sessionStorage.getItem('build') === build) return false;
    sessionStorage.setItem('build', build);
  } catch {
    return false;
  }
  location.reload();
  return true;
}

function send(message) {
  if (socket?.readyState !== WebSocket.OPEN) return false;
  socket.send(JSON.stringify(message));
  return true;
}

/** Asks DeezRust: resolves with the answer, `{slow}` when it is too much at once, or `{lost}`. */
function ask(question) {
  return new Promise((resolve) => {
    lastQuestion += 1;
    if (status !== 'on' || !send({ ...question, id: lastQuestion })) return resolve({ lost: true });
    questions.set(lastQuestion, resolve);
  });
}

export const search = (text) => ask({ t: 'search', text });
export const add = (track) => ask({ t: 'add', track });
export const takeBack = (track) => ask({ t: 'takeBack', track });
