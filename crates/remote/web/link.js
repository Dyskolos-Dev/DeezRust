// The connection to DeezRust: pairing, coming back by itself, questions and orders.
import { agree, digits, helloProof, hex, pairProof, uncover, uncoverBytes, uncoverHome, uncoverUnder, unhex, x25519 } from './crypto.js';

const KEPT = 'deezrust.remote';
const CODE = /^[0-9a-hjkmnp-tv-z]{26}$/;
const BUILD = document.querySelector('meta[name=build]').content;
/** Waits between two tries, in milliseconds; the last one goes on. */
const WAITS = [0, 400, 1000, 2000, 3000, 5000];
/** Without any news for this long, on a page being looked at, the connection is dead. */
const PING = 8000;
const PONG = 3500;

/** What a move carries: the code that pairs us at the name, and the address we come from. */
const MOVE = /^#move\.([0-9a-z]{26})@([\d.]+(?::\d+)?)$/;
/** For the name to answer. Past it, the address does very well. */
const NAMING = 4000;

/** Opened from the home screen. On an iPhone, that has a storage of its own. */
export const atHome = navigator.standalone === true || matchMedia('(display-mode: standalone)').matches;

export const isApple = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.userAgent.includes('Mac') && navigator.maxTouchPoints > 1);

/** Where an icon that asks to join keeps its half of the key: iOS may close it meanwhile. */
const ASKED = 'deezrust.ask';
/** As long as DeezRust waits for an icon that is no longer there. */
const AWAY = 300_000;

/** A code for the home screen is good for ten minutes: one this old is replaced. */
const OLD = 300_000;
const DEAD = 600_000;

/** Opened by the name of the computer, which holds when its address changes. */
export const byName = !/^[\d.]+(:|$)/.test(location.host);

let kept = read();
/** The code of the QR, until it is used. */
let code = null;
let socket = null;
let attempts = 0;
let retry = 0;
let silence = 0;
let questions = new Map();
let lastQuestion = 0;
let handler = { status() {}, state() {}, async quiet() { return false; }, leave() {}, settled() {}, join() {}, partyCode() {} };
/** The address of the computer, as long as it is the one this page came from: it goes without its name. */
let address;
let detour = false;
/** The address we were sent here from, until we are in. */
let from = null;
/** The name failed us: this page stays at the address. */
let stay = false;
let moves = 0;
/** This icon has no way in, and asks for one: our secret, in hexadecimal. */
let asking = null;
/** The code in the address of this page, for the icon that would be made of it. */
let offered = null;

/**
 * 'pairing', 'connecting', 'on', 'lost', 'joining' (this icon waits for a yes), or why it stopped:
 * 'unpaired', 'code', 'removed', 'busy', 'declined'.
 */
export let status = 'connecting';
/** The number this icon shows, for the person to compare. */
export let number = '';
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
  const move = MOVE.exec(location.hash);
  if (move) [, code, from] = move;
  else if (location.hash === '#stay') stay = true;
  if (move || location.hash === '#stay') return history.replaceState(history.state, '', '/');
  const found = readCode(location.hash);
  const fromHome = location.hash.startsWith('#home.');
  history.replaceState(history.state, '', '/');
  // An icon of the home screen always opens with the code it was made with.
  if (found && !(fromHome && kept)) code = found;
}

// An iPhone gives its icons a storage of their own, without our secret. What an icon does keep is
// the address of the page it was made of: as long as this page may become one, its address holds a
// code, that works once, for ten minutes, on this phone only. The fragment is never sent.

function offer(oldest) {
  if (!isApple || atHome || document.visibilityState !== 'visible') return;
  if (offered && Date.now() - offered.at > DEAD) withdraw();
  if (status === 'on' && (!offered || Date.now() - offered.at > oldest)) send({ t: 'home' });
}

/** A new code in the address, whatever the age of the one it holds. */
export const offerAgain = () => offer(-1);

function showOffer() {
  const hash = offered ? `#home.${offered.code}` : '';
  if (isApple && !atHome && location.hash !== hash) history.replaceState(history.state, '', `/${hash}`);
}

function withdraw() {
  offered = null;
  showOffer();
}

/** The icon asks to join the phone it is on, whose browser is paired. */
export function askToJoin() {
  asking = null;
  try {
    const { secret, at } = JSON.parse(localStorage.getItem(ASKED));
    if (Date.now() - at < AWAY && /^[0-9a-f]{64}$/.test(secret)) asking = secret;
  } catch {
    // None yet.
  }
  asking ??= hex(crypto.getRandomValues(new Uint8Array(32)));
  begin();
}

function keepAsking(secret) {
  asking = secret;
  try {
    if (secret) localStorage.setItem(ASKED, JSON.stringify({ secret, at: Date.now() }));
    else localStorage.removeItem(ASKED);
  } catch {
    // It asks again from the start if it is closed.
  }
}

/** The person said yes, or no, to the icon `id`. */
export const answerJoin = (id, yes) => send({ t: 'join', id, yes });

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
  // Each entry of the history has an address of its own.
  addEventListener('popstate', showOffer);
  setInterval(() => offer(OLD), 30_000);
  setInterval(() => { if (status === 'on' && document.visibilityState === 'visible') ping(PONG); }, PING);
  begin();
}

function begin() {
  attempts = 0;
  if (!code && !kept && !asking) {
    if (isApple && atHome) return askToJoin();
    return become('unpaired');
  }
  become(code ? 'pairing' : 'connecting');
  connect();
}

/** Pairs with a code that was typed. */
export function pairWith(typed) {
  code = typed;
  begin();
}

function check() {
  if (status === 'on') { offer(10_000); return ping(2000); }
  // It may have been asleep: only a new connection tells.
  if (status === 'joining') return retryNow();
  // An icon of an Android phone has the storage of the browser, where a code may have been scanned.
  if (status === 'unpaired' && (kept = read())) return begin();
  // Not while a try goes on: cut in the middle of pairing, the code would be used up for nothing.
  if (!socket && ['lost', 'connecting', 'pairing'].includes(status)) retryNow();
  // Refused, but not told that we were removed: worth another try.
  if (status === 'removed' && kept) begin();
}

export function retryNow() {
  attempts = 0;
  detour = false;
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
  // A phone may not find a name for a moment, or with a VPN: every other try does without.
  detour = status !== 'on' && !detour;
  if (status === 'on') attempts = 0;
  if (attempts >= 2 && goBack()) return;
  if (status === 'on' || status === 'connecting' || (status === 'joining' && attempts >= 2)) become('lost');
  retry = setTimeout(connect, WAITS[Math.min(attempts, WAITS.length - 1)]);
  attempts += 1;
}

function stop(why) {
  if ((why === 'code' || why === 'removed') && goBack()) return;
  drop();
  if (why !== 'busy') withdraw();
  become(why);
}

function connect() {
  drop();
  socket = new WebSocket(`ws://${detour && address ? address : location.host}/ws`);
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
      // Before anything else: after an update, the rest may not be said the same way.
      if (message.build && message.build !== BUILD && !code && renew(message.build)) return;
      const nonce = unhex(message.nonce);
      const hello = kept && { device: kept.device, proof: helloProof(kept.secret, nonce) };
      pending = { code, nonce };
      if (code) send({ t: 'pair', proof: pairProof(code, nonce), before: hello || null });
      else if (asking) {
        // Even with a secret: it is one that was refused.
        keepAsking(asking);
        send({ t: 'ask', key: hex(x25519(unhex(asking))) });
      } else send({ t: 'hello', ...hello });
      silence = setTimeout(lose, 5000);
      break;
    }
    case 'paired':
      keep({ device: message.device, secret: uncover(pending.code, pending.nonce, message.secret) });
      code = null;
      keepAsking(null);
      break;
    case 'asked':
      pending.key = agree(unhex(asking), unhex(message.key));
      number = digits(pending.key);
      attempts = 0;
      // The number may be a new one.
      if (status === 'joining') handler.status(status);
      become('joining');
      break;
    case 'accepted':
      code = uncoverUnder(pending.key, unhex(message.nonce), message.code);
      begin();
      break;
    case 'declined':
      keepAsking(null);
      stop('declined');
      break;
    case 'join':
      if (message.id) handler.join(message.id, uncoverHome(kept.secret, unhex(message.nonce), message.number));
      else handler.join(null);
      break;
    case 'refused':
      if (message.why === 'busy') {
        stop('busy');
        retry = setTimeout(begin, 61_000);
      } else if (code) {
        code = null;
        // Scanned twice: this phone is paired already. An icon has another way.
        if (kept || (isApple && atHome)) begin();
        else stop('code');
      } else {
        // The secret stays: only `removed` is a last word.
        stop('removed');
      }
      break;
    case 'welcome':
      if (message.build !== BUILD && renew(message.build)) return;
      computer = message.computer;
      attempts = 0;
      from = null;
      // Only the one this page came from is open to it.
      if (address === undefined) address = message.address;
      else if (address !== message.address) address = null;
      become('on');
      offer(10_000);
      move(message.host);
      break;
    case 'removed':
      keep(null);
      stop('removed');
      break;
    case 'state':
      handler.state(message);
      break;
    case 'home':
      offered = { code: uncoverHome(kept.secret, unhex(message.nonce), message.code), at: Date.now() };
      showOffer();
      break;
    case 'move':
      moving?.(uncoverHome(kept.secret, unhex(message.nonce), message.code));
      break;
    case 'partyCode':
      handler.partyCode(message.number && { ...message, modules: uncoverBytes(kept.secret, unhex(message.nonce), message.modules) });
      break;
    case 'answer':
      questions.get(message.id)?.answer(message);
      questions.delete(message.id);
      break;
  }
}

/** Waits for the code of a move. */
let moving = null;

/**
 * Opens the page again at the name of the computer, which stays when its address changes: what a
 * browser keeps, our secret and the icon of the home screen, belongs to the address of the page.
 * Only if this phone finds that name: some do not, and nothing changes for them.
 */
async function move(host) {
  moves += 1;
  const turn = moves;
  moving = null;
  // An icon of the home screen cannot go elsewhere; and without a storage, there is nothing to save.
  const useful = host && host !== location.host && !atHome && !stay && read();
  const found = useful && await answers(host) && turn === moves && await handler.quiet();
  // Another connection has its own turn.
  if (turn !== moves) return;
  if (!found || !send({ t: 'move' })) return handler.settled();
  moving = (secret) => {
    moving = null;
    handler.leave(`http://${host}/#move.${secret}@${location.host}`);
  };
}

/** Whether `host` is this same DeezRust, seen from this phone. */
function answers(host) {
  return new Promise((resolve) => {
    const picture = new Image();
    const timer = setTimeout(() => { picture.src = ''; resolve(false); }, NAMING);
    const end = (found) => () => { clearTimeout(timer); resolve(found()); };
    // The size of the picture in src/http.rs: another machine would not answer with that one.
    picture.onload = end(() => picture.naturalWidth === 47 && picture.naturalHeight === 80);
    picture.onerror = end(() => false);
    picture.src = `http://${host}/here.svg?${Date.now()}`;
  });
}

/** The name did not keep its word: the address we come from knows us. */
function goBack() {
  if (!from) return false;
  drop();
  location.replace(`http://${from}/#stay`);
  return true;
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
  // An icon would ask to join again at once.
  stop(atHome ? 'removed' : 'unpaired');
}
