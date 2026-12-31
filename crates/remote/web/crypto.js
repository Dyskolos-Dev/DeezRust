// SHA-256 (FIPS 180-4) and HMAC (RFC 2104). The browser has them, but refuses them to a page that
// comes over plain HTTP; see src/crypto.rs for what they prove.
const K = [];
const START = [];
// The first 32 bits of the fractional parts of the cube and square roots of the first primes.
for (let n = 2; K.length < 64; n++) {
  let prime = true;
  for (let d = 2; d * d <= n; d++) if (n % d === 0) prime = false;
  if (!prime) continue;
  if (START.length < 8) START.push((Math.sqrt(n) % 1) * 2 ** 32 | 0);
  K.push((Math.cbrt(n) % 1) * 2 ** 32 | 0);
}

const turn = (x, n) => (x >>> n) | (x << (32 - n));

export function sha256(bytes) {
  const length = (((bytes.length + 8) >> 6) + 1) * 64;
  const padded = new Uint8Array(length);
  padded.set(bytes);
  padded[bytes.length] = 0x80;
  const view = new DataView(padded.buffer);
  view.setUint32(length - 4, bytes.length * 8);
  const hash = START.slice();
  const w = new Int32Array(64);
  for (let block = 0; block < length; block += 64) {
    for (let i = 0; i < 16; i++) w[i] = view.getInt32(block + i * 4);
    for (let i = 16; i < 64; i++) {
      const a = w[i - 15], b = w[i - 2];
      const s0 = turn(a, 7) ^ turn(a, 18) ^ (a >>> 3);
      const s1 = turn(b, 17) ^ turn(b, 19) ^ (b >>> 10);
      w[i] = w[i - 16] + s0 + w[i - 7] + s1;
    }
    let [a, b, c, d, e, f, g, h] = hash;
    for (let i = 0; i < 64; i++) {
      const s1 = turn(e, 6) ^ turn(e, 11) ^ turn(e, 25);
      const t1 = (h + s1 + ((e & f) ^ (~e & g)) + K[i] + w[i]) | 0;
      const s0 = turn(a, 2) ^ turn(a, 13) ^ turn(a, 22);
      const t2 = (s0 + ((a & b) ^ (a & c) ^ (b & c))) | 0;
      [h, g, f, e, d, c, b, a] = [g, f, e, (d + t1) | 0, c, b, a, (t1 + t2) | 0];
    }
    [a, b, c, d, e, f, g, h].forEach((x, i) => { hash[i] = (hash[i] + x) | 0; });
  }
  const out = new DataView(new ArrayBuffer(32));
  hash.forEach((x, i) => out.setInt32(i * 4, x));
  return new Uint8Array(out.buffer);
}

const join = (...parts) => Uint8Array.from(parts.flatMap((part) => [...part]));

/** `key`: 64 bytes at most. */
function hmac(key, message) {
  const pad = (byte) => Uint8Array.from({ length: 64 }, (_, i) => (key[i] ?? 0) ^ byte);
  return sha256(join(pad(0x5c), sha256(join(pad(0x36), message))));
}

const text = (string) => new TextEncoder().encode(string);
const xor = (a, b) => a.map((byte, i) => byte ^ b[i]);

export const hex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('');
export const unhex = (string) => Uint8Array.from(string.match(/../g) ?? [], (b) => parseInt(b, 16));

/** Proves that we know the code of the QR. */
export const pairProof = (code, nonce) => hex(hmac(text(code), join(text('pair'), nonce)));

/** Our secret, which came hidden under the code. */
export const uncover = (code, nonce, hidden) => hex(xor(unhex(hidden), hmac(text(code), join(text('secret'), nonce))));

/** The code for the home screen, which came hidden under our secret. */
export function uncoverHome(secret, nonce, hidden) {
  const mask = hmac(sha256(unhex(secret)), join(text('home'), nonce));
  return String.fromCharCode(...xor(unhex(hidden), mask));
}

/** Proves that we know our secret. */
export function helloProof(secret, nonce) {
  const bytes = unhex(secret);
  return hex(xor(bytes, hmac(sha256(bytes), join(text('hello'), nonce))));
}
