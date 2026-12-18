// The web wallet's key code against the chain's vectors (spec/vectors/prim) and the Rust wallet's own output
// (web/tests/vectors/wallet.jsonl, written by `cargo run -p goose-wallet --example web_vectors`).
//
//   sh web/tests/run.sh
import { cpSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import * as W from '../src/wallet-core.js';
import { argon2id } from '@noble/hashes/argon2.js';

const HERE = dirname(fileURLToPath(import.meta.url));
const SPEC = join(HERE, '..', '..', 'spec', 'vectors', 'prim');
const lines = (p) => readFileSync(p, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
const h = (s) => W.unhex(s);
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const throws = (f, what) => { try { f(); check(false, what + ' (no error)'); } catch { ok++; } };

// ---- the chain's vectors
for (const v of lines(join(SPEC, 'keys.jsonl'))) {
  if (v.op !== 'wallet_keys') continue;
  const k = W.keysFromSecret(h(v.in.secret));
  check(W.hex(k.pk) === v.out.pk && (!v.out.addr || W.hex(k.addr) === v.out.addr), v.id);
}
for (const v of lines(join(SPEC, 'mldsa.jsonl'))) {
  if (v.op === 'mldsa_sign') {
    const k = W.keysFromSecret(h(v.in.secret));
    check(W.hex(W.sign(k, h(v.in.msg), h(v.in.ctx), new Uint8Array(32))) === v.out.sig, v.id);
  } else {
    const want = typeof v.out === 'object' ? (v.out.ok ?? v.out.valid) : v.out;
    check(W.verify(h(v.in.pk), h(v.in.msg), h(v.in.sig), h(v.in.ctx)) === want, v.id);
  }
}
for (const v of lines(join(SPEC, 'address.jsonl'))) {
  if (v.op === 'address') check(W.hex(W.addressOf(h(v.in.pk))) === v.out.addr, v.id);
  if (v.op === 'addr_class') check(W.addrClass(h(v.in.addr)) === v.out.class, v.id);
}
for (const v of lines(join(SPEC, 'hash.jsonl'))) {
  if (v.op === 'hash') check(W.hex(W.taggedHash(v.in.net_id, v.in.kind, h(v.in.data))) === v.out.hash, v.id);
}

// ---- the Rust wallet's output
const rust = lines(join(HERE, 'vectors', 'wallet.jsonl'));
const nets = Object.fromEntries(rust.filter((v) => v.op === 'net').map((v) => [v.net, v]));
check(Object.keys(nets).length >= 1, 'the vectors name a network');
for (const v of rust) {
  if (v.op === 'send') {
    const net = { netId: v.net, chainId: h(nets[v.net].chain_id) };
    check(nets[v.net].ctx_tx === `${v.net}/tx`, 'ctx_tx ' + v.net);
    const k = W.keysFromSecret(h(v.secret));
    const to = W.decodeAddress(v.to);
    const mine = W.buildSend(net, k, to, v.amount, v.fee, v.nonce);
    // The signature is hedged (random), so the bytes before it, the id and the length must match, and each
    // side's signature must verify.
    const sigLen = 2420;
    const head = (t) => t.slice(0, t.length - 2 * sigLen);
    check(mine.txid === v.txid, 'txid ' + v.nonce);
    check(mine.tx.length === v.tx.length && head(mine.tx) === head(v.tx), 'send bytes ' + v.nonce);
    const core = W.sendCore(k.addr, to, v.amount, v.fee, v.nonce);
    const msg = W.concat(net.chainId, core), ctx = new TextEncoder().encode(`${v.net}/tx`);
    check(W.verify(k.pk, msg, h(v.tx.slice(-2 * sigLen)), ctx), 'Rust signature verifies');
    check(W.verify(k.pk, msg, h(mine.tx.slice(-2 * sigLen)), ctx), 'own signature verifies');
  }
  if (v.op === 'words') {
    check(W.toWords(h(v.secret)) === v.words, 'words');
    check(W.hex(W.fromWords(v.words.toUpperCase().replace(/ /g, '  '))) === v.secret, 'words back');
    check(W.keysFromSecret(h(v.secret)).address === v.addr, 'address text');
  }
  if (v.op === 'passphrase') {
    check(W.hex(W.secretWithPassphrase(h(v.words_bytes), v.passphrase)) === v.secret, 'passphrase secret');
    check(W.keysFromWords(h(v.words_bytes), v.passphrase).address === v.addr, 'passphrase address');
  }
  if (v.op === 'keyfile') {
    const { head, keys } = W.openKeyfile(v.file, v.password);
    check(keys.address === v.addr && W.hex(keys.secret) === v.secret, 'desktop key file opens');
    check(W.hex(keys.words) === v.words_bytes, "desktop key file's words");
    check(!JSON.stringify(head).includes(v.secret) && !Object.values(head).includes(v.secret), 'no secret in the head');
    check(JSON.stringify(keys) === JSON.stringify({ address: v.addr }) && String(keys) === v.addr, 'keys print as the address only');
    if (v.password) {
      throws(() => W.openKeyfile(v.file, v.password + 'x'), 'wrong password refused');
      const again = W.sealKeyfile(keys, head.net, 'another password 9');
      const back = W.openKeyfile(again, 'another password 9').keys;
      check(back.address === v.addr && W.hex(back.words) === W.hex(keys.words) && back.passphrase === keys.passphrase,
        'web key file round trip');
      const o = JSON.parse(v.file);
      const mineO = JSON.parse(again);
      check(JSON.stringify(Object.keys(o)) === JSON.stringify(Object.keys(mineO)), 'same fields in the same order');
      const changed = { ...o, addr: W.encodeAddress(new Uint8Array(32).fill(7)) };
      throws(() => W.openKeyfile(JSON.stringify(changed), v.password), 'changed address refused');
    }
  }
}

// ---- words, addresses and amounts: the errors people see
throws(() => W.fromWords('abandon '.repeat(23)), '23 words');
throws(() => W.fromWords('abandon '.repeat(23) + 'notaword'), 'unknown word');
throws(() => W.fromWords('abandon '.repeat(24)), 'bad checksum');
throws(() => W.passphraseOk(''), 'empty passphrase');
const a = W.encodeAddress(new Uint8Array(32).fill(3));
check(W.hex(W.decodeAddress(a)) === '03'.repeat(32), 'address round trip');
check(W.hex(W.decodeAddress(a.toUpperCase())) === '03'.repeat(32), 'uppercase address');
check(W.decodeAddress(a.slice(0, -1) + (a.endsWith('q') ? 'p' : 'q')) === null, 'typo refused');
check(W.decodeAddress('Goose1' + a.slice(6)) === null, 'mixed case refused');
check(W.decodeAddress('03'.repeat(32)) !== null, 'hex address');
check(W.parseAmount('1.5', 100000000n) === 150000000n && W.parseAmount('.00000001', 100000000) === 1n, 'amounts');
check(W.parseAmount('1.', 100000000) === 100000000n, 'trailing dot');
for (const t of ['', '.', '-1', '1e3', '0.000000001', '1,5', '18446744073709551616']) throws(() => W.parseAmount(t, 100000000), 'amount ' + t);
check(W.showAmount(150000000n, 100000000) === '1.5' && W.showAmount(1n, 100000000) === '0.00000001' && W.showAmount(0, 100000000) === '0', 'show amounts');

// ---- numbers out of range are refused, never wrapped
{
  const k = W.keysFromSecret(new Uint8Array(32).fill(1));
  const net = { netId: 'goosecoin-main', chainId: new Uint8Array(32) };
  const to = new Uint8Array(32).fill(2);
  for (const [am, fee, nonce] of [[-1n, 1, 1], [2n ** 64n, 1, 1], [1, -1, 1], [1, 1, -1], [1, 1, 2n ** 64n], [1.5, 1, 1], [2 ** 53, 1, 1]]) {
    throws(() => W.buildSend(net, k, to, am, fee, nonce), `send ${am} ${fee} ${nonce}`);
  }
  throws(() => W.buildSend(net, k, null, 1, 1, 1), 'send to null');
  check(W.buildSend(net, k, to, 2n ** 64n - 1n, 0, 2n ** 64n - 1n).tx.length === 2 * (89 + 2420), 'u64 max send');
  throws(() => W.showAmount(-5n, 100000000), 'show negative');
  throws(() => W.showAmount(2n ** 64n, 100000000), 'show too big');
  check(W.showAmount(2n ** 64n - 1n, 100000000) === '184467440737.09551615', 'show u64 max');
}
// ---- a passphrase is NFKD-normalised: composed and decomposed spellings give one key
{
  const w = new Uint8Array(32).fill(9);
  check(W.hex(W.secretWithPassphrase(w, 'g\u00fcnther')) === W.hex(W.secretWithPassphrase(w, 'gu\u0308nther')), 'NFKD passphrase');
}
// ---- only real bytes make a key; an empty passphrase is refused
throws(() => W.keysFromSecret('a'.repeat(32)), 'string secret');
throws(() => W.keysFromSecret(Array(32).fill(1)), 'array secret');
throws(() => W.keysFromWords(new Uint8Array(32), ''), 'empty passphrase key');
throws(() => W.buildSend({ netId: 'goosecoin-main', chainId: '00'.repeat(32) }, W.keysFromSecret(new Uint8Array(32)), new Uint8Array(32), 1, 1, 1), 'hex chain id');
// ---- a key file without Argon2 settings says so
throws(() => W.openKeyfile(JSON.stringify({ file: 'goosecoin-3 key', version: 1, net: 'n', addr: 'a', protected: true }), 'pw'), 'no kdf');

// ---- the same key file with Argon2 done elsewhere (the page's worker): both ways round, and a wrong password
{
  const kdf = async (pw, salt, m, t, p) => argon2id(new TextEncoder().encode(pw), salt, { m, t, p, dkLen: 32 });
  const k = W.keysFromWords(new Uint8Array(32).fill(5), 'pp');
  const a = await W.sealKeyfileWith(kdf, k, 'goosecoin-main', 'a long password 1');
  const b = W.sealKeyfile(k, 'goosecoin-main', 'a long password 1');
  check(W.openKeyfile(a, 'a long password 1').keys.address === k.address, 'async seal, sync open');
  check((await W.openKeyfileWith(kdf, b, 'a long password 1')).keys.address === k.address, 'sync seal, async open');
  check(W.hex((await W.openKeyfileWith(kdf, a, 'a long password 1')).keys.words) === W.hex(k.words), 'async words');
  let refused = false;
  try { await W.openKeyfileWith(kdf, a, 'a long password 2'); } catch { refused = true; }
  check(refused, 'async wrong password refused');
  refused = false;
  try { await W.openKeyfileWith(async () => new Uint8Array(31), a, 'a long password 1'); } catch { refused = true; }
  check(refused, 'a short Argon2 key refused');
}

// ---- malformed localStorage JSON shapes in goose-web.js fall back safely instead of crashing
{
  const lsData = new Map();
  const netName = 'goosecoin-3-test';
  const kKey = (k) => `goose-web/${netName}/${k}`;
  globalThis.window = globalThis;
  globalThis.top = globalThis;
  globalThis.self = globalThis;
  globalThis.document = { documentElement: { classList: { add() {} } } };
  globalThis.localStorage = {
    getItem: (k) => (lsData.has(k) ? lsData.get(k) : null),
    setItem: (k, v) => { lsData.set(k, String(v)); },
    removeItem: (k) => { lsData.delete(k); },
  };
  globalThis.addEventListener = () => {};
  globalThis.setInterval = () => 0;
  // Node 20 does not define global `navigator` (introduced in Node 21); provide a minimal stub.
  Object.defineProperty(globalThis, 'navigator', { configurable: true, value: {} });
  globalThis.Worker = class MockKdfWorker {
    postMessage(data) {
      queueMicrotask(() => {
        try {
          const key = argon2id(data.pw, data.salt, { m: data.m, t: data.t, p: data.p, dkLen: 32 });
          if (this.onmessage) this.onmessage({ data: { key } });
        } catch (err) {
          if (this.onmessage) this.onmessage({ data: { error: String(err) } });
        }
      });
    }
    terminate() {}
  };
  let omitContentLength = false;
  globalThis.fetch = async () => {
    const raw = JSON.stringify({ height: '1', time: '1800000000', ready: true, net_id: netName, chain_id: '11'.repeat(32) });
    return {
      ok: true,
      status: 200,
      headers: omitContentLength ? new Headers() : new Headers({ 'content-length': String(new TextEncoder().encode(raw).length) }),
      body: null,
      text: async () => raw,
    };
  };

  const stage = mkdtempSync(join(tmpdir(), 'goose-web-shapes-test-'));
  try {
    writeFileSync(join(stage, 'package.json'), '{"type":"module"}\n');
    for (const f of ['goose-web.js', 'wallet-core.js', 'reads.js']) {
      cpSync(join(HERE, '..', 'src', f), join(stage, f));
    }
    writeFileSync(
      join(stage, 'net.js'),
      `export default ${JSON.stringify({
        net: netName,
        chainId: '11'.repeat(32),
        node: 'http://127.0.0.1:9',
        minFee: '1000',
        genesisTime: 1700000000,
        version: '1.0.1',
      })};\n`
    );
    try {
      symlinkSync(join(HERE, '..', 'vendor'), join(stage, 'node_modules'), 'junction');
    } catch {
      cpSync(join(HERE, '..', 'vendor'), join(stage, 'node_modules'), { recursive: true });
    }
    await import(pathToFileURL(join(stage, 'goose-web.js')).href);
    const G = globalThis.window.goose;

    // Non-array JSON shapes (null, object, number, string, corrupt JSON) must fall back to [] cleanly.
    for (const raw of ['null', '{}', '42', '"str"', 'not-json']) {
      lsData.set(kKey('contacts'), raw);
      const r = await G.call('contacts.list');
      check(Array.isArray(r.contacts) && r.contacts.length === 0, `contacts.list handles malformed storage ${raw}`);
    }
    // Array containing malformed elements filters cleanly without throwing.
    const validAddr = W.keysFromSecret(new Uint8Array(32).fill(4)).address;
    lsData.set(kKey('contacts'), JSON.stringify([null, 123, { name: 9, address: validAddr }, { name: 'Good', address: validAddr }]));
    const rValid = await G.call('contacts.list');
    check(rValid.contacts.length === 1 && rValid.contacts[0].name === 'Good', 'contacts.list keeps only valid entries');

    // Malformed sends storage shape also falls back cleanly instead of throwing TypeError.
    const pw = 'test-password-1234';
    const kf = W.sealKeyfile(W.keysFromSecret(new Uint8Array(32).fill(6)), netName, pw);
    lsData.set(kKey('keyfile'), kf);
    await G.call('wallet.unlock', { password: pw });
    for (const raw of ['null', '{"bad":1}', '99', 'not-json']) {
      lsData.set(kKey('sends'), raw);
      const act = await G.call('wallet.activity');
      check(Array.isArray(act.items) && act.items.length === 0, `wallet.activity handles malformed sends ${raw}`);
    }
    // capped() without streaming body must refuse missing Content-Length and accept valid Content-Length.
    omitContentLength = false;
    const okStatus = await G.call('chain.status');
    check(okStatus.height === 1, 'chain.status succeeds with valid Content-Length');
    omitContentLength = true;
    let missingClRefused = false;
    try { await G.call('chain.status'); } catch { missingClRefused = true; }
    check(missingClRefused, 'chain.status refuses non-streaming response missing Content-Length');
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }
}

console.log(`web wallet core: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
