// The byte, hash, address and amount helpers of the web wallet's key code (wallet-core.js, which exports them again). Nothing here
// knows a key: this is all that reading the chain needs, so the website's explorer page loads this part alone.
import { sha3_256 } from '@noble/hashes/sha3.js';

const enc = new TextEncoder();

// ------------------------------------------------------------------ bytes

export function hex(b) {
  let s = '';
  for (const x of b) s += x.toString(16).padStart(2, '0');
  return s;
}

export function unhex(s, n) {
  if (typeof s !== 'string' || !/^[0-9a-fA-F]*$/.test(s) || s.length % 2 || (n !== undefined && s.length !== 2 * n)) {
    throw new Error(n === undefined ? 'not hex' : `not ${n} bytes of hex`);
  }
  const out = new Uint8Array(s.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(s.slice(2 * i, 2 * i + 2), 16);
  return out;
}

export function concat(...parts) {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let i = 0;
  for (const p of parts) { out.set(p, i); i += p.length; }
  return out;
}

const U64_MAX = 0xffffffffffffffffn;

/** A whole number 0 ..= 2^64-1 as a BigInt (a BigInt or a safe integer goes in), or an error. */
export function u64(x, what = 'a number') {
  if (!(typeof x === 'bigint' || Number.isSafeInteger(x))) throw new Error(`${what} is not a whole number`);
  const v = BigInt(x);
  if (v < 0n || v > U64_MAX) throw new Error(`${what} is out of range`);
  return v;
}

// ------------------------------------------------------------------ hashes and addresses (01 §2, §3)

/** H(kind, data) = SHA3-256( u8(len(tag)) || tag || data ), tag = NET_ID "/" kind */
export function taggedHash(netId, kind, data) {
  const tag = enc.encode(`${netId}/${kind}`);
  if (tag.length > 255) throw new Error('hash tag longer than 255 bytes');
  return sha3_256(concat(Uint8Array.of(tag.length), tag, data));
}

/** A(pk) = SHA3-256( "goosecoin|addr|" || pk ) */
export function addressOf(pk) {
  return sha3_256(concat(enc.encode('goosecoin|addr|'), pk));
}

/** 01 §3: reserved when the first 31 bytes are zero, otherwise plain. */
export function addrClass(a) {
  return a.subarray(0, 31).every((x) => x === 0) ? 'reserved' : 'plain';
}

// bech32m (BIP-350), human-readable part "goose": the same as goose-node/src/addr.rs.
const CHARSET = 'qpzry9x8gf2tvdw0s3jn54khce6mua7l';
const BECH32M = 0x2bc830a3;
const HRP = 'goose';

function polymod(values) {
  const G = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
  let chk = 1;
  for (const v of values) {
    const top = chk >>> 25;
    chk = (((chk & 0x1ffffff) << 5) ^ v) >>> 0;
    for (let i = 0; i < 5; i++) if ((top >>> i) & 1) chk = (chk ^ G[i]) >>> 0;
  }
  return chk;
}

function hrpExpand(hrp) {
  const out = [];
  for (const c of hrp) out.push(c.charCodeAt(0) >> 5);
  out.push(0);
  for (const c of hrp) out.push(c.charCodeAt(0) & 31);
  return out;
}

function convert(data, from, to, pad) {
  let acc = 0, bits = 0;
  const out = [], max = (1 << to) - 1;
  for (const v of data) {
    if (v >> from) return null;
    acc = (acc << from) | v;
    bits += from;
    while (bits >= to) { bits -= to; out.push((acc >> bits) & max); }
    acc &= (1 << bits) - 1;
  }
  if (pad) { if (bits) out.push((acc << (to - bits)) & max); }
  else if (bits >= from || ((acc << (to - bits)) & max)) return null;
  return out;
}

/** 32 address bytes -> "goose1..." */
export function encodeAddress(a) {
  if (a.length !== 32) throw new Error('an address is 32 bytes');
  const data = convert(a, 8, 5, true);
  const m = polymod([...hrpExpand(HRP), ...data, 0, 0, 0, 0, 0, 0]) ^ BECH32M;
  let out = HRP + '1';
  for (const d of data) out += CHARSET[d];
  for (let i = 0; i < 6; i++) out += CHARSET[(m >>> (5 * (5 - i))) & 31];
  return out;
}

/** "goose1..." (lowercase or uppercase, not mixed) or 64 lowercase hex digits -> 32 bytes, or null. */
export function decodeAddress(text) {
  const s0 = String(text).trim();
  if (/^[0-9a-f]{64}$/.test(s0)) return unhex(s0, 32);
  if (s0.length > 90 || (s0.toLowerCase() !== s0 && s0.toUpperCase() !== s0)) return null;
  const s = s0.toLowerCase();
  const pos = s.lastIndexOf('1');
  if (pos < 1) return null;
  const hrp = s.slice(0, pos), rest = s.slice(pos + 1);
  if (rest.length < 6 || ![...hrp].every((c) => c.charCodeAt(0) >= 33 && c.charCodeAt(0) <= 126)) return null;
  const data = [];
  for (const c of rest) { const i = CHARSET.indexOf(c); if (i < 0) return null; data.push(i); }
  if (polymod([...hrpExpand(hrp), ...data]) !== BECH32M || hrp !== HRP) return null;
  const bytes = convert(data.slice(0, -6), 5, 8, false);
  return bytes && bytes.length === 32 ? Uint8Array.from(bytes) : null;
}

// ------------------------------------------------------------------ amounts and text

/** "1.5" GOOSE -> base units (BigInt; at most as many decimals as the coin has, no sign, no exponent). */
export function parseAmount(text, coin) {
  const places = String(coin).length - 1;
  const t = String(text);
  const m = /^(\d*)(?:\.(\d*))?$/.exec(t);
  const bad = () => new Error(`${JSON.stringify(t)} is not an amount of GOOSE`);
  if (!m || (!m[1] && !m[2]) || (m[2] || '').length > places) throw bad();
  const v = BigInt(m[1] || '0') * BigInt(coin) + BigInt((m[2] || '').padEnd(places, '0') || '0');
  if (v > U64_MAX) throw bad();
  return v;
}

/** Base units -> "1.5" GOOSE. */
export function showAmount(units, coin) {
  const u = u64(units, 'the amount'), c = BigInt(coin);
  const places = String(coin).length - 1;
  const w = u / c, f = u % c;
  if (f === 0n) return w.toString();
  return `${w}.${f.toString().padStart(places, '0').replace(/0+$/, '')}`;
}

/** Rust's White_Space, which its str::trim takes off (JavaScript's trim also takes U+FEFF and not U+0085). */
const RUST_SPACE = new Set([0x9, 0xa, 0xb, 0xc, 0xd, 0x20, 0x85, 0xa0, 0x1680, 0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005,
  0x2006, 0x2007, 0x2008, 0x2009, 0x200a, 0x2028, 0x2029, 0x202f, 0x205f, 0x3000]);
export const isRustSpace = (c) => RUST_SPACE.has(c);
export function rustTrim(s) {
  const a = Array.from(s);
  let i = 0, j = a.length;
  while (i < j && RUST_SPACE.has(a[i].codePointAt(0))) i++;
  while (j > i && RUST_SPACE.has(a[j - 1].codePointAt(0))) j--;
  return a.slice(i, j).join('');
}
