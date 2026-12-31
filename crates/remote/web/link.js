// The connection to DeezRust: pairing, coming back by itself, questions and orders.
import { helloProof, pairProof, uncover, uncoverHome, unhex } from './crypto.js';

const KEPT = 'deezrust.remote';
const CODE = /^[0-9a-hjkmnp-tv-z]{26}$/;
const BUILD = document.querySelector('meta[name=build]').content;
/** Waits between two tries, in milliseconds; the last one goes on. */
const WAITS = [0, 400, 1000, 2000, 3000, 5000];
/** Without any news for this long, on a page being looked at, the connection is dead. */
const PING = 8000;
const PONG = 3500;

/** Opened from the home screen. On an iPhone, that has a storage of its own. */
export const atHome = navigator.standalone === true || matchMedia('(display-mode: standalone)').matches;

let kept = read();
/** The code of the QR, until it is used. */
let code = null;
let socket = null;
let attempts = 0;
let retry = 0;
let silence = 0;
let questions = new Map();
let lastQuestion = 0;
let handler = { status() {}, state() {}, home() {} };

/** 'pairing', 'connecting', 'on', 'lost', or why it stopped: 'unpaired', 'code', 'removed', 'busy'. */
export let status = 'connecting';
export let computer = '';

function read() {
  try {
    const { device, secret } = JSON.parse(localStorage.getItem(KEPT));
    return device && /^[0-9a-f]{64}$/.test(secret) ? { device, secret } : null;
  } catch {
    return null;
  }
}

function keep(value) {
  kept = value;
  try {
    if (value) localStorage.setItem(KEPT, JSON.stringify(value));
    else localStorage.removeItem(KEPT);
  } catch {
    // Private browsing: paired until the page is closed.
  }
}

/** The code in a link or in what was typed; null when there is none. */
export function readCode(text) {
  const last = text.slice(text.indexOf('#') + 1).replace(/^home\./, '');
  const letters = last.toLowerCase().replace(/[\s-]/g, '').replace(/o/g, '0').replace(/[il]/g, '1');
  return CODE.test(letters) ? letters : null;
}

/** Takes the code out of the address: it must not stay in the history. */
function takeCode() {
  if (location.hash.length < 2) return;
  const found = readCode(location.hash);
  const fromHome = location.hash.startsWith('#home.');
  history.replaceState(history.state, '', '/');
  // An icon of the home screen always opens with the code it was made with.
  if (found && !(fromHome && kept)) code = found;
}

function become(next) {
  if (next === status && next !== 'pairing') return;
  status = next;
  handler.status(next);
}

export function start(handlers) {
  handler = handlers;
  takeCode();
  addEventListener('hashchange', () => {
    if (location.hash.startsWith('#home.')) return;
    takeCode();
    if (code) begin();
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
  if (!code && !kept) return become('unpaired');
  become(code ? 'pairing' : 'connecting');
  connect();
}

/** Pairs with a code that was typed. */
export function pairWith(typed) {
  code = typed;
  begin();
}

function check() {
  if (status === 'on') return ping(2000);
  // Not while a try goes on: cut in the middle of pairing, the code would be used up for nothing.
  if (!socket && ['lost', 'connecting', 'pairing'].includes(status)) retryNow();
}

export function retryNow() {
  attempts = 0;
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
  if (!socket) return;
  socket.onopen = socket.onmessage = socket.onclose = null;
  socket.close();
  socket = null;
}

/** The connection is gone: come back. */
function lose() {
  drop();
  for (const { answer } of questions.values()) answer({ failed: '' });
  questions = new Map();
  if (status === 'on') attempts = 0;
  if (status === 'on' || status === 'connecting') become('lost');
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

let pending = null;

function receive(message) {
  clearTimeout(silence);
  switch (message.t) {
    case 'challenge': {
      const nonce = unhex(message.nonce);
      const hello = kept && { device: kept.device, proof: helloProof(kept.secret, nonce) };
      pending = { code, nonce };
      send(code ? { t: 'pair', proof: pairProof(code, nonce), before: hello || null } : { t: 'hello', ...hello });
      silence = setTimeout(lose, 5000);
      break;
    }
    case 'paired':
      keep({ device: message.device, secret: uncover(pending.code, pending.nonce, message.secret) });
      code = null;
      break;
    case 'refused':
      if (message.why === 'busy') {
        stop('busy');
        retry = setTimeout(begin, 61_000);
      } else if (code) {
        code = null;
        // Scanned twice: this phone is paired already.
        if (kept) begin();
        else stop('code');
      } else {
        keep(null);
        stop('removed');
      }
      break;
    case 'welcome':
      if (message.build !== BUILD && renew(message.build)) return;
      computer = message.computer;
      attempts = 0;
      become('on');
      break;
    case 'removed':
      keep(null);
      stop('removed');
      break;
    case 'state':
      handler.state(message);
      break;
    case 'home':
      handler.home(uncoverHome(kept.secret, unhex(message.nonce), message.code));
      break;
    case 'answer':
      questions.get(message.id)?.answer(message);
      questions.delete(message.id);
      break;
  }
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

/** False when there is no connection to send it on. */
export function send(message) {
  if (socket?.readyState !== WebSocket.OPEN) return false;
  socket.send(JSON.stringify(message));
  return true;
}

/** Asks DeezRust: resolves with the answer, or `{failed: why}`. */
export function ask(question) {
  return new Promise((resolve) => {
    lastQuestion += 1;
    const id = lastQuestion;
    if (status !== 'on' || !send({ ...question, id })) return resolve({ failed: '' });
    questions.set(id, { answer: resolve });
  });
}

/** Forgets the computer, and has it forget this phone. */
export function forget() {
  send({ t: 'forget' });
  keep(null);
  stop('unpaired');
}
