// The web wallet's key code: the same bytes as the desktop wallet (node/crates/goose-wallet and goose-rules),
// checked against spec/vectors and against vectors the Rust wallet writes (web/tests). Nothing here talks to a
// network or keeps anything: it makes keys, words, addresses, key files and signed sends, and nothing else.
//
// Secrets are Uint8Arrays; callers wipe them (wipe()) when done. A browser cannot promise that no copy stays in
// memory, so the page keeps keys only while the wallet is unlocked.
import { ml_dsa44 } from '@noble/post-quantum/ml-dsa.js';
import { sha3_256 } from '@noble/hashes/sha3.js';
import { argon2id } from '@noble/hashes/argon2.js';
import { xchacha20poly1305 } from '@noble/ciphers/chacha.js';
import { entropyToMnemonic, mnemonicToEntropy, mnemonicToSeedSync } from '@scure/bip39/index.js';
import { wordlist } from '@scure/bip39/wordlists/english.js';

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

export function wipe(...bufs) {
  for (const b of bufs) if (b && b.fill) b.fill(0);
}

export function random(n) {
  const b = new Uint8Array(n);
  globalThis.crypto.getRandomValues(b);
  return b;
}

const U64_MAX = 0xffffffffffffffffn;

/** A whole number 0 ..= 2^64-1 as a BigInt (a BigInt or a safe integer goes in), or an error. */
export function u64(x, what = 'a number') {
  if (!(typeof x === 'bigint' || Number.isSafeInteger(x))) throw new Error(`${what} is not a whole number`);
  const v = BigInt(x);
  if (v < 0n || v > U64_MAX) throw new Error(`${what} is out of range`);
  return v;
}

function u64le(x, what) {
  const b = new Uint8Array(8);
  new DataView(b.buffer).setBigUint64(0, u64(x, what), true);
  return b;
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

// bech32m (BIP-350), human-readable part "goose": the same as goose-wallet/src/addr.rs.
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

// ------------------------------------------------------------------ keys (01 §4)

/**
 * The wallet key of a 32-byte secret: xi = SHA3-256("goosecoin|mldsa44|" || secret), ML-DSA-44 KeyGen(xi).
 * `words` are the 32 bytes the 24 words show (the secret itself unless a passphrase was chosen).
 */
export function keysFromSecret(secret, words = secret, passphrase = false) {
  bytes32(secret, 'a secret');
  bytes32(words, "the words' bytes");
  const xi = sha3_256(concat(enc.encode('goosecoin|mldsa44|'), secret));
  const { publicKey, secretKey } = ml_dsa44.keygen(xi);
  wipe(xi);
  const addr = addressOf(publicKey);
  const address = encodeAddress(addr);
  return {
    secret: Uint8Array.from(secret), words: Uint8Array.from(words), passphrase: passphrase === true,
    pk: publicKey, sk: secretKey, addr, address,
    // JSON and logs show the address only, as the desktop's Debug does: a key never reaches a log.
    toJSON: () => ({ address }), toString: () => address,
  };
}

function bytes32(b, what) {
  if (!(b instanceof Uint8Array) || b.length !== 32) throw new Error(`${what} is not 32 bytes`);
  return b;
}

export function wipeKeys(k) {
  if (k) wipe(k.secret, k.words, k.sk);
}

/** A hedged signature (01 §4: verification does not depend on the 32 random bytes). `rnd` only for tests. */
export function sign(keys, msg, ctx, rnd) {
  return ml_dsa44.sign(msg, keys.sk, { context: ctx, extraEntropy: rnd ?? random(32) });
}

export function verify(pk, msg, sig, ctx) {
  try { return ml_dsa44.verify(sig, msg, pk, { context: ctx }); } catch { return false; }
}

// ------------------------------------------------------------------ recovery words (goose-wallet/src/words.rs)

export const PASSPHRASE_MAX = 256;
const SEED_TAG = enc.encode('goosecoin|bip39-seed|');

export function toWords(bytes32) {
  return entropyToMnemonic(bytes32, wordlist);
}

/** 24 words -> their 32 bytes. Spaces and case do not matter. Errors say what is wrong. */
export function fromWords(text) {
  const norm = String(text).split(/\s+/).filter(Boolean).map((w) => w.toLowerCase());
  if (norm.length !== 24) throw new Error(`24 words are needed, not ${norm.length}`);
  const i = norm.findIndex((w) => !wordlist.includes(w));
  if (i >= 0) throw new Error(`word ${i + 1} is not on the list`);
  try {
    return mnemonicToEntropy(norm.join(' '), wordlist);
  } catch {
    throw new Error('the words do not check out: one is wrong or out of order');
  }
}

export function passphraseOk(p) {
  if (!p) throw new Error('an empty passphrase is no passphrase: type one, or leave the option off');
  if (enc.encode(p).length > PASSPHRASE_MAX) throw new Error(`a passphrase is at most ${PASSPHRASE_MAX} bytes`);
}

/** The secret from the words' bytes and a BIP-39 passphrase: SHA3-256("goosecoin|bip39-seed|" || BIP-39 seed). */
export function secretWithPassphrase(words32, passphrase) {
  passphraseOk(passphrase);
  const seed = mnemonicToSeedSync(toWords(words32), passphrase);
  const s = sha3_256(concat(SEED_TAG, seed));
  wipe(seed);
  return s;
}

/** `passphrase` null or undefined: none. An empty passphrase is refused (as on the desktop). */
export function keysFromWords(words32, passphrase) {
  if (passphrase === null || passphrase === undefined) return keysFromSecret(words32);
  const s = secretWithPassphrase(words32, passphrase);
  const k = keysFromSecret(s, words32, true);
  wipe(s);
  return k;
}

// ------------------------------------------------------------------ the key file (goose-wallet/src/keyfile.rs)

export const FILE_KIND = 'goosecoin-3 key';
export const VERSION = 1;
export const M_KIB = 65536, T_COST = 3, P_COST = 1;
const M_MAX = 262144, T_MAX = 8, P_MAX = 8;

function aad(net, addr, m, t, p, salt, passphrase) {
  return enc.encode(`${FILE_KIND}|${VERSION}|${net}|${addr}|argon2id|${m}|${t}|${p}|${hex(salt)}` +
    (passphrase ? '|passphrase' : ''));
}

function derive(password, salt, m, t, p) {
  return argon2id(enc.encode(password), salt, { t, m, p, dkLen: 32 });
}

/** The key file's text, sealed with `password` (Argon2id, then XChaCha20-Poly1305), as the desktop writes it. */
export function sealKeyfile(keys, net, password) {
  const s = sealStart(keys, password);
  return sealEnd(s, keys, net, derive(password, s.salt, M_KIB, T_COST, P_COST));
}

/**
 * sealKeyfile with the Argon2id step done by `kdf(password, salt, m_kib, t, p)` (a promise of the 32-byte key), so a
 * page can run it off its main thread.
 */
export async function sealKeyfileWith(kdf, keys, net, password) {
  const s = sealStart(keys, password);
  let k;
  try { k = await kdf(password, s.salt, M_KIB, T_COST, P_COST); } catch (e) { wipe(s.plain); throw e; }
  return sealEnd(s, keys, net, k);
}

function sealStart(keys, password) {
  if (!password) throw new Error('the web wallet always uses a password');
  const plain = keys.passphrase ? concat(keys.secret, keys.words) : Uint8Array.from(keys.secret);
  return { plain, salt: random(16), nonce: random(24) };
}

function sealEnd({ plain, salt, nonce }, keys, net, k) {
  let sealed;
  try {
    bytes32(k, 'the Argon2 key');
    sealed = xchacha20poly1305(k, nonce, aad(net, keys.address, M_KIB, T_COST, P_COST, salt, keys.passphrase))
      .encrypt(plain);
  } finally {
    wipe(k, plain);
  }
  const v = {
    file: FILE_KIND, version: VERSION, net, addr: keys.address, protected: true,
    kdf: { name: 'argon2id', m_kib: M_KIB, t: T_COST, p: P_COST, salt: hex(salt) },
    cipher: 'xchacha20poly1305', nonce: hex(nonce), sealed: hex(sealed),
  };
  if (keys.passphrase) v.passphrase = true;
  return JSON.stringify(v, null, 2) + '\n';
}

/** The file's plain fields, without opening it. */
export function readHead(text) {
  let o;
  try { o = JSON.parse(text); } catch { throw new Error('this is not a key file'); }
  if (!o || typeof o !== 'object' || Array.isArray(o)) throw new Error('this is not a key file');
  if (o.file !== FILE_KIND) throw new Error('this is not a goosecoin-3 key file');
  if (o.version !== VERSION) throw new Error('this key file was written by a newer wallet');
  if (typeof o.net !== 'string') throw new Error('the key file names no network');
  if (typeof o.addr !== 'string') throw new Error('the key file names no address');
  if (typeof o.protected !== 'boolean') throw new Error('the key file does not say if it is protected');
  if (o.passphrase !== undefined && typeof o.passphrase !== 'boolean') {
    throw new Error("the key file's passphrase field is not true or false");
  }
  return { net: o.net, addr: o.addr, protected: o.protected, passphrase: o.passphrase === true };
}

/**
 * Opens a desktop or web key file. Returns { head, keys }. A file without a password opens too.
 * The Argon2 bounds are the desktop's (up to 256 MiB, 8 passes): the page uses openKeyfileWith, off its main thread.
 */
export function openKeyfile(text, password) {
  const o = openStart(text, password);
  return openEnd(o, o.kdf ? derive(password, o.kdf.salt, o.kdf.m, o.kdf.t, o.kdf.p) : null);
}

/** openKeyfile with the Argon2id step done by `kdf(password, salt, m_kib, t, p)`, as in sealKeyfileWith. */
export async function openKeyfileWith(kdf, text, password) {
  const o = openStart(text, password);
  return openEnd(o, o.kdf ? await kdf(password, o.kdf.salt, o.kdf.m, o.kdf.t, o.kdf.p) : null);
}

function openStart(text, password) {
  const h = readHead(text);
  const o = JSON.parse(text); // kept here only: a file without a password holds the secret in plain sight
  const n = h.passphrase ? 64 : 32;
  if (!h.protected) {
    const secret = unhexField(o.secret, 32, 'secret');
    const words = h.passphrase ? unhexField(o.words, 32, 'words') : Uint8Array.from(secret);
    return { h, secret, words };
  }
  if (!password) throw new Error('this key file is protected by a password');
  const kdf = o.kdf;
  if (!kdf || typeof kdf !== 'object' || Array.isArray(kdf)) throw new Error('the key file has no Argon2 settings');
  if (kdf.name !== 'argon2id' || o.cipher !== 'xchacha20poly1305') {
    throw new Error('the key file uses a seal this wallet does not know');
  }
  const num = (k, max) => {
    const x = kdf[k];
    if (!Number.isInteger(x) || x < 1 || x > max) throw new Error(`the key file's Argon2 setting ${k} is out of bounds`);
    return x;
  };
  const m = num('m_kib', M_MAX), t = num('t', T_MAX), p = num('p', P_MAX);
  const salt = unhexField(kdf.salt, 16, 'salt'), nonce = unhexField(o.nonce, 24, 'nonce');
  const sealed = unhexField(o.sealed, n + 16, 'sealed secret');
  return { h, n, nonce, sealed, kdf: { m, t, p, salt } };
}

function openEnd(o, k) {
  const { h } = o;
  let { secret, words } = o;
  if (o.kdf) {
    const { m, t, p, salt } = o.kdf;
    let opened;
    try {
      bytes32(k, 'the Argon2 key');
      opened = xchacha20poly1305(k, o.nonce, aad(h.net, h.addr, m, t, p, salt, h.passphrase)).decrypt(o.sealed);
    } catch {
      throw new Error('wrong password, or the key file was changed');
    } finally {
      wipe(k);
    }
    secret = opened.slice(0, 32);
    words = opened.slice(o.n - 32, o.n);
    wipe(opened);
  }
  const keys = keysFromSecret(secret, words, h.passphrase);
  wipe(secret, words);
  if (keys.address !== h.addr) {
    wipeKeys(keys);
    throw new Error("the key file's address is not the address of its secret");
  }
  return { head: h, keys };
}

function unhexField(v, n, what) {
  if (typeof v !== 'string') throw new Error(`the key file has no ${what}`);
  try { return unhex(v, n); } catch { throw new Error(`the key file's ${what} is not ${n} bytes of hex`); }
}

// ------------------------------------------------------------------ sends (01 §7.1, goose-wallet/src/send.rs)

const TX_SEND = 0x01;

/** type || from || to || amount || fee || nonce (89 bytes) */
export function sendCore(from, to, amount, fee, nonce) {
  return concat(Uint8Array.of(TX_SEND), from, to, u64le(amount, 'the amount'), u64le(fee, 'the fee'),
    u64le(nonce, 'the nonce'));
}

/**
 * The signed send and its id, as hex. `net` is { netId, chainId (32 bytes) }; amounts are base units (BigInt or
 * a safe integer). The public key goes in only with nonce 0 (the account's first send).
 */
export function buildSend(net, keys, to, amount, fee, nonce, rnd) {
  bytes32(to, 'the address to send to');
  bytes32(net.chainId, 'the chain id');
  const core = sendCore(keys.addr, to, amount, fee, nonce);
  const sig = sign(keys, concat(net.chainId, core), enc.encode(`${net.netId}/tx`), rnd);
  const tx = u64(nonce) === 0n ? concat(core, keys.pk, sig) : concat(core, sig);
  return { txid: hex(taggedHash(net.netId, 'txid', core)), tx: hex(tx) };
}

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

// ------------------------------------------------------------------ signed messages (goose-wallet/src/message.rs)
// A wallet proves it holds its address by signing one line of text; anyone checks it with the text alone. Not a chain
// rule. The context `goosecoin|msg` has no `/` (every context of the rules is NET_ID "/" kind) and the bytes start with
// `goosecoin|signed-message|` (every signed record of the rules starts with the CHAIN_ID): a signed message is never a send.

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

/** Signs `text` with the wallet's key: the proof as text, checked before it is given. `rnd` only for tests. */
export function signMessage(keys, text, rnd) {
  messageTextOk(text);
  const proof = armorMessage(text, keys.pk, sign(keys, messageBytes(text), MSG_CONTEXT, rnd));
  try { verifyMessage(proof); } catch (e) { throw new Error(`the new signature does not check: ${e.message}`); }
  return proof;
}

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
