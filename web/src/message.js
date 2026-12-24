// Signed messages, read and checked (goose-wallet/src/message.rs); wallet-core.js signs them, and exports this again.
// A wallet proves it holds its address by signing one line of text; anyone checks it with the text alone. Not a chain
// rule. The context `goosecoin|msg` has no `/` (every context of the rules is NET_ID "/" kind) and the bytes start with
// `goosecoin|signed-message|` (every signed record of the rules starts with the CHAIN_ID): a signed message is never a send.
import { ml_dsa44 } from '@noble/post-quantum/ml-dsa.js';
import { concat, hex, addressOf, encodeAddress, decodeAddress, rustTrim } from './core.js';

const enc = new TextEncoder();

export function verify(pk, msg, sig, ctx) {
  try { return ml_dsa44.verify(sig, msg, pk, { context: ctx }); } catch { return false; }
}

// no lone surrogate half (a loop, not a lookbehind, which older Safari cannot read)
function wellFormed(s) {
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c >= 0xd800 && c <= 0xdbff) { const d = s.charCodeAt(i + 1); if (!(d >= 0xdc00 && d <= 0xdfff)) return false; i++; }
    else if (c >= 0xdc00 && c <= 0xdfff) return false;
  }
  return true;
}

export const MSG_CONTEXT = enc.encode('goosecoin|msg');
const MSG_PREFIX = enc.encode('goosecoin|signed-message|');
export const MSG_MAX_BYTES = 1024;
const BEGIN = '-----BEGIN GOOSECOIN SIGNED MESSAGE-----', SIGNATURE = '-----BEGIN SIGNATURE-----', END = '-----END GOOSECOIN SIGNED MESSAGE-----';
const PK_BYTES = 1312, SIG_BYTES = 2420;

/** One line of 1 to 1024 bytes: no control characters, line or paragraph separators, BOM or direction marks, no blank
 * at either end, not starting with `-----` (message.rs text_ok). */
export function messageTextOk(text) {
  if (typeof text !== 'string' || text === '') throw new Error('the message is empty');
  if (!wellFormed(text)) throw new Error('the message is not plain text');
  if (enc.encode(text).length > MSG_MAX_BYTES) throw new Error(`the message is longer than ${MSG_MAX_BYTES} bytes`);
  if (rustTrim(text) !== text) throw new Error('the message starts or ends with a blank');
  if (text.startsWith('-----')) throw new Error('the message starts with -----');
  if (/[\u0000-\u001f\u007f-\u009f\u2028\u2029\u200e\u200f\u061c\ufeff\u202a-\u202e\u2066-\u2069]/.test(text)) {
    throw new Error('the message is one line of plain text: no line breaks, tabs or hidden direction marks');
  }
}

/** PREFIX || u16(len(text)) || text, the length little-endian. */
export function messageBytes(text) {
  const t = enc.encode(text);
  return concat(MSG_PREFIX, Uint8Array.of(t.length & 0xff, t.length >> 8), t);
}

const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
export function b64encode(b) {
  let out = '';
  for (let i = 0; i < b.length; i += 3) {
    const n = (b[i] << 16) | ((b[i + 1] ?? 0) << 8) | (b[i + 2] ?? 0), k = Math.min(3, b.length - i);
    for (let j = 0; j < 4; j++) out += j <= k ? B64[(n >> (18 - 6 * j)) & 63] : '=';
  }
  return out;
}
/** Strict standard base64: padded, no blanks, padding bits zero (one text for each byte string); null otherwise. */
export function b64decode(s) {
  if (s.length % 4) return null;
  const out = [];
  for (let q = 0; q < s.length; q += 4) {
    const quad = s.slice(q, q + 4), pad = quad.length - quad.replace(/=+$/, '').length;
    if (pad > 2 || (pad && q + 4 !== s.length)) return null;
    let n = 0;
    for (const c of quad.slice(0, 4 - pad)) { const v = B64.indexOf(c); if (v < 0) return null; n = (n << 6) | v; }
    n <<= 6 * pad;
    const bytes = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
    if (bytes.slice(3 - pad).some((x) => x !== 0)) return null;
    out.push(...bytes.slice(0, 3 - pad));
  }
  return Uint8Array.from(out);
}

export const armorMessage = (text, pk, sig) =>
  `${BEGIN}\n${text}\n${SIGNATURE}\naddress: ${encodeAddress(addressOf(pk))}\nkey: ${b64encode(pk)}\nsig: ${b64encode(sig)}\n${END}\n`;

/** Checks a proof: `{address, addr, message}`, or throws in words. Text around it (a chat message) is ignored, and so
 * are `\r`, blanks at the ends of lines and blank lines in the signature part; the rest is exactly as armorMessage writes. */
export function verifyMessage(proof) {
  // as Rust's str::lines: a last line break ends the last line, it does not start an empty one
  const all = String(proof).split('\n');
  if (all.length > 1 && all[all.length - 1] === '') all.pop();
  const lines = all.map(rustTrim);
  const start = lines.indexOf(BEGIN);
  if (start < 0) throw new Error(`no ${BEGIN} line`);
  const text = lines[start + 1];
  if (text === undefined) throw new Error('the message line is missing');
  if (lines[start + 2] !== SIGNATURE) throw new Error(`the message is one line, followed by ${SIGNATURE}`);
  messageTextOk(text);
  const f = {};
  let ended = false;
  for (const l of lines.slice(start + 3)) {
    if (l === END) { ended = true; break; }
    if (l === '') continue;
    const at = l.indexOf(':');
    if (at < 0) throw new Error(`${JSON.stringify(Array.from(l).slice(0, 40).join(''))} is not a field`);
    const name = l.slice(0, at);
    if (!['address', 'key', 'sig'].includes(name)) throw new Error(`unknown field ${JSON.stringify(Array.from(name).slice(0, 20).join(''))}`);
    if (name in f) throw new Error(`the field ${name} is there twice`);
    f[name] = rustTrim(l.slice(at + 1));
  }
  if (!ended) throw new Error(`no ${END} line`);
  if (f.address === undefined) throw new Error('the address is missing');
  if (f.key === undefined) throw new Error('the key is missing');
  const pk = b64decode(f.key);
  if (!pk) throw new Error('the key is not base64');
  if (f.sig === undefined) throw new Error('the sig is missing');
  const sig = b64decode(f.sig);
  if (!sig) throw new Error('the sig is not base64');
  if (!f.address.startsWith('goose1')) throw new Error('the address is not a goose1 address');
  // only the goose1 spelling (decodeAddress would also take hex and blanks, which message.rs does not)
  const a = /^goose1[qpzry9x8gf2tvdw0s3jn54khce6mua7l]+$/.test(f.address) ? decodeAddress(f.address) : null;
  if (!a) throw new Error('the address has a typo');
  if (pk.length !== PK_BYTES || sig.length !== SIG_BYTES) throw new Error('the key or the sig has the wrong length');
  if (hex(addressOf(pk)) !== hex(a)) throw new Error('the key does not belong to the address');
  if (!verify(pk, messageBytes(text), sig, MSG_CONTEXT)) throw new Error('the signature does not match the message');
  return { address: encodeAddress(a), addr: a, message: text };
}
