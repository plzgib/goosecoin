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
import { hex, unhex, concat, u64, taggedHash, addressOf, encodeAddress, isRustSpace } from './core.js';
import { MSG_CONTEXT, messageTextOk, messageBytes, armorMessage, verifyMessage } from './message.js';
export * from './core.js';
export * from './message.js';

const enc = new TextEncoder();

export function wipe(...bufs) {
  for (const b of bufs) if (b && b.fill) b.fill(0);
}

export function random(n) {
  const b = new Uint8Array(n);
  globalThis.crypto.getRandomValues(b);
  return b;
}

function u64le(x, what) {
  const b = new Uint8Array(8);
  new DataView(b.buffer).setBigUint64(0, u64(x, what), true);
  return b;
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

// ------------------------------------------------------------------ recovery words (goose-wallet/src/words.rs)

export const PASSPHRASE_MIN = 10;
export const PASSPHRASE_MAX = 256;
const SEED_TAG = enc.encode('goosecoin|bip39-seed|');

/** The words of a text as words.rs takes them: Rust's blanks part them, and so does the invisible U+FEFF of a paste. */
function rustSplitWords(s) {
  const out = [];
  let cur = '';
  for (const ch of s) {
    const c = ch.codePointAt(0);
    if (isRustSpace(c) || c === 0xfeff) {
      if (cur) { out.push(cur); cur = ''; }
    } else {
      cur += ch;
    }
  }
  if (cur) out.push(cur);
  return out;
}

export function toWords(bytes32) {
  return entropyToMnemonic(bytes32, wordlist);
}

/** 24 words -> their 32 bytes. Spaces and case do not matter. Errors say what is wrong. */
export function fromWords(text) {
  const norm = rustSplitWords(String(text)).map((w) => w.toLowerCase());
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
  if (typeof p !== 'string') throw new Error('the passphrase is text');
  if (!p) throw new Error('an empty passphrase is no passphrase: type one, or leave the option off');
  if (enc.encode(p).length > PASSPHRASE_MAX) throw new Error(`a passphrase is at most ${PASSPHRASE_MAX} bytes`);
}

/** A passphrase for a NEW wallet: passphraseOk, and at least PASSPHRASE_MIN characters. */
export function newPassphraseOk(p) {
  passphraseOk(p);
  if ([...p].length < PASSPHRASE_MIN) {
    throw new Error(`a passphrase needs at least ${PASSPHRASE_MIN} characters: a short one can be guessed quickly if the 24 words are found`);
  }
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

// ------------------------------------------------------------------ signed messages (message.js reads and checks them)

/** Signs `text` with the wallet's key: the proof as text, checked before it is given. `rnd` only for tests. */
export function signMessage(keys, text, rnd) {
  messageTextOk(text);
  const proof = armorMessage(text, keys.pk, sign(keys, messageBytes(text), MSG_CONTEXT, rnd));
  try { verifyMessage(proof); } catch (e) { throw new Error(`the new signature does not check: ${e.message}`); }
  return proof;
}
