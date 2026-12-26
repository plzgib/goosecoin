// The web wallet's key code against the chain's vectors (spec/vectors/prim) and the Rust wallet's own output
// (web/tests/vectors/wallet.jsonl, written by `cargo run -p goose-wallet --example web_vectors`).
//
//   sh web/tests/run.sh
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import * as W from '../src/wallet-core.js';
import { argon2id } from '@noble/hashes/argon2.js';
import { page, SCRIPTS, UI } from './dom.mjs';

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
{
  const w0 = W.toWords(new Uint8Array(32));
  check(W.hex(W.fromWords(w0.replace(/ /g, '\u0085'))) === '00'.repeat(32), 'words split on U+0085 like Rust');
  // pasted words can carry the invisible U+FEFF. It is a blank, as in words.rs and on the screens: their own two lines
  // (ui/app.js) are run here on the same text, so the same paste gives the same wallet everywhere
  const wordList = new Function(/const WORD_GAP = .*\n *const wordList = .*/.exec(readFileSync(join(UI, 'app.js'), 'utf8'))[0] + '\nreturn wordList;')();
  const read = (t) => { try { return W.hex(W.fromWords(t)); } catch (e) { return e.message; } };
  const gaps = '\t\n\x0b\x0c\r \u0085\u00a0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000';
  for (const gap of gaps) {
    const pasted = gap + w0.toUpperCase().replaceAll(' ', gap) + gap;
    const label = `U+${gap.codePointAt(0).toString(16).toUpperCase()}`;
    check(read(pasted) === '00'.repeat(32), `web recovery words split on ${label}`);
    check(wordList(pasted.toLowerCase()).join(' ') === w0, `screen recovery words split on ${label}`);
  }
  for (const [where, pasted] of [['at the start', '\ufeff' + w0], ['at the end', w0 + '\ufeff'], ['between two words', w0.replace(' ', '\ufeff')],
    ['among blanks', w0.replace(' ', ' \ufeff ')], ['everywhere', '\ufeff' + w0.replace(/ /g, '\ufeff') + '\ufeff']]) {
    check(read(pasted) === '00'.repeat(32), `words pasted with U+FEFF ${where}: ${read(pasted)}`);
    check(wordList(pasted).join(' ') === w0, `the screens read U+FEFF ${where} as a blank`);
  }
  // inside a word it breaks the word in two, as it always did: 25 words are refused
  const broken = w0.replace('art', 'a\ufeffrt');
  check(read(broken) === '24 words are needed, not 25' && wordList(broken).length === 25, `U+FEFF inside a word: ${read(broken)}`);
}

// ---- setup submits through the real screen, with a stand-in for the wallet
{
  const words = Array(24).fill('word').join(' ');
  const setup = async (passphrase, { restore = false, password = 'test password' } = {}) => {
    const calls = [];
    const goose = { call: async (name, args) => {
      if (name === 'app.info') return { wallet: 'none', net: 'goosecoin-3-test', version: 'test' };
      if (name === 'wallet.create' || name === 'wallet.restore') {
        calls.push({ name, args });
        return { words, warnings: restore ? ['Test restore warning.'] : [] };
      }
      return {};
    } };
    const p = page('', { goose, setTimeout: () => 0 });
    const find = (s) => p.document.querySelector(s);
    for (const f of SCRIPTS) p.run(f);
    await p.settle();
    p.click(find(restore ? '[data-act="g-restore"]' : '[data-act="g-new"]'));
    if (restore) {
      p.type(find('#g-rw'), words);
      p.submit(find('[data-form="g-rwords"]'));
    }
    const toggle = find('#g-pp-on');
    toggle.checked = true;
    for (const change of p.document.on.change) change({ target: toggle });
    const hint = find('#g-pp-box .hint')?.textContent;
    for (const id of ['#g-pw', '#g-pw2']) p.type(find(id), password);
    for (const id of ['#g-pp', '#g-pp2']) p.type(find(id), passphrase);
    p.submit(find('[data-form="g-pass"]'));
    await p.settle();
    return { calls, hint, error: find('#g-err')?.textContent };
  };

  const short = await setup('123456789');
  check(short.hint === 'Use at least 10 characters for a new passphrase.', 'create shows the new passphrase minimum');
  check(short.error === 'A passphrase needs at least 10 characters: a short one can be guessed quickly if the 24 words are found.',
    'a 9-character passphrase gets the passphrase message');
  check(short.calls.length === 0, 'a 9-character passphrase never reaches wallet.create');

  const exact = ' 12345678 ';
  const made = await setup(exact);
  check(made.calls.length === 1 && made.calls[0].name === 'wallet.create' && made.calls[0].args.passphrase === exact,
    'create sends the 10-character passphrase once, preserving both spaces');

  const restored = await setup('x', { restore: true });
  check(restored.hint === undefined, 'restore omits the new passphrase minimum');
  check(restored.calls.length === 1 && restored.calls[0].name === 'wallet.restore' && restored.calls[0].args.passphrase === 'x',
    'restore sends the one-character passphrase once');

  const shortPassword = await setup(exact, { password: 'short' });
  check(shortPassword.error === 'Use at least 10 characters. Three or four words in a row work well.' && shortPassword.calls.length === 0,
    'a short password gets the password message and stops setup');
}

throws(() => W.passphraseOk(''), 'empty passphrase');
throws(() => W.newPassphraseOk(''), 'new empty passphrase');
for (const short of ['x', ' ', 'pp', 'TREZOR', '123456789', 'äöüäöüäöü']) {
  throws(() => W.newPassphraseOk(short), `new short passphrase ${JSON.stringify(short)}`);
  W.passphraseOk(short);
  check(W.keysFromWords(new Uint8Array(32), short).passphrase === true, `legacy short passphrase ${JSON.stringify(short)}`);
}
W.newPassphraseOk('ÄÖÜäöüßéèê');
W.newPassphraseOk('a'.repeat(256));
throws(() => W.newPassphraseOk('a'.repeat(257)), 'new passphrase over 256 bytes');
{
  const astral = '\u{1f600}';
  throws(() => W.newPassphraseOk(astral.repeat(9)), 'nine astral characters are below the floor');
  W.newPassphraseOk(astral.repeat(10));
  W.newPassphraseOk(astral.repeat(64));
  throws(() => W.passphraseOk(astral.repeat(64) + 'x'), 'legacy passphrase over 256 UTF-8 bytes');
  throws(() => W.newPassphraseOk(astral.repeat(64) + 'x'), 'new passphrase over 256 UTF-8 bytes');
}
// pinned 5e404a7 golden vectors (lengths 1..=9, spaces, NFC/NFD, NFKD) and short-pw + short-pp keyfile
{
  const w7 = new Uint8Array(32).fill(7);
  for (const [pp, wantSec, wantAddr] of [
    ['x', 'b68516a1ffd5c181bd7719dac560a84c5e75cf1fe0280a50ea5fde87793ce702', 'goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl'],
    [' ', '962bbf87cda1c5b44a277206393bc99078365cc12cf97fc271f454a4c1768d73', 'goose1fxzldmhefyddpqu3wkhz2j0fqsj2csxkwwmqg0ur2utndrf86qesf5jzh4'],
    ['pp', '0068ff0b531c611ab82306d1676674a47b2cb46468a2d57e61a3365686398c1f', 'goose19j9srqd98l4lu5rwgrczsz3vx5v5u3c3cppdxes3mx53vhm543jqn6qw0k'],
    ['123', 'c599dbd451cff8538506a9f524d0240ba1569db950ad045a57feed81790190bf', 'goose1p7f6ar6a6z6zw2xdt960mfcqqtsyqg0p3dfhevgnefetc3ang2hq3h498h'],
    ['1234', 'd4b111aa421329934fa2484ed7a4f5beb77bfff96afa8b6b1e07b2e0e95cdec0', 'goose1tdk8pnq2lt45q6s2aj8ltek672y5vvtvaqajnhp5xjqctq3eql5slqeqw0'],
    ['12345', '6a68d28051b6bcb29001fa61c9d1300ca863d792df0bce57da3cd179ab3d0352', 'goose1g4rhd0sfl5tqzpn0gzvae4882823ypcd0nw0fwclkjkyzg6xe65sm74c20'],
    ['TREZOR', 'a83f881e47bd274d61ab054b4c7c40308409c254d4cf5103529bedd7c347f307', 'goose1j0e0ygsq764z3ct2m5zgepyr70ngl026c2vt2kr2ktgt6jpn5sqstxhlt8'],
    ['g\u00fcnther', 'f3120e0dd0bcf2deee4062ba75765bacf2b80df8fc54742cb999f9917f6d40eb', 'goose1wfssuyccz94l9rmn5gn4slmtg795gptnjardpahjfp0ah00csj2sarfz6c'],
    ['gu\u0308nther', 'f3120e0dd0bcf2deee4062ba75765bacf2b80df8fc54742cb999f9917f6d40eb', 'goose1wfssuyccz94l9rmn5gn4slmtg795gptnjardpahjfp0ah00csj2sarfz6c'],
    ['12345678', '2ebaa393bccda827d91c45a4beea33bbc1e2d58f7c14a8282b46d4624d1ef5c6', 'goose1fhz6uwpy0eh5gmeeve2z3uzyarkmrjjwelc2yp86t70gm2vnqfjqyj2fmd'],
    ['123456789', 'caa4db77811175bd88e9bc13729fccdd9ca517374882509a6858503336ae03c0', 'goose1f2wjsmy45pa9mwe2zmmgjhrtux9p0rttu7dz0jls4shwnktv75csqeshrk'],
    ['\ufb01sh', '6b69e1dc704b319c1fd9ad37c55fad0d5bbb4744a526cf2e7a6669b63c9a12a6', 'goose18cel0ts5p0czyptajwwrmq3s6qg0zx8hmpk8f04e836ncr9kufms4ypav0'],
    ['fish', '6b69e1dc704b319c1fd9ad37c55fad0d5bbb4744a526cf2e7a6669b63c9a12a6', 'goose18cel0ts5p0czyptajwwrmq3s6qg0zx8hmpk8f04e836ncr9kufms4ypav0'],
    [' a ', 'a7c756866b6d5c901250378aec2088fe2efd9be98379a8fb6d0427ee233a8687', 'goose1yf6468t9smdptsqlc2n3d7u348vmgx4hy65gvyhh8ps9x3ulctxswyx7s7'],
  ]) {
    const lk = W.keysFromWords(w7, pp);
    check(W.hex(lk.secret) === wantSec && lk.address === wantAddr, `pinned 5e404a7 passphrase ${JSON.stringify(pp)}`);
    W.wipeKeys(lk);
  }
  const legacyKf = '{\n  "file": "goosecoin-3 key",\n  "version": 1,\n  "net": "goosecoin-3-test",\n  "addr": "goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl",\n  "protected": true,\n  "kdf": {\n    "name": "argon2id",\n    "m_kib": 65536,\n    "t": 3,\n    "p": 1,\n    "salt": "59bc9d4aee2f772819021d1adc7f6a73"\n  },\n  "cipher": "xchacha20poly1305",\n  "nonce": "08cb6f75262e831e20d005ed4a5c7ffeaf3ec33c99f5b57a",\n  "sealed": "b44a543ee8b8f57db972eb2e610a83cad250e323cf3d438391192d48533eaee037cbf44934a08ea618ca0c24e109895f0bf259b38fd8e2303ccf43e90101cfa9bd656bee7ffb7b13216d172cf7868a9f",\n  "passphrase": true\n}\n';
  const opened = W.openKeyfile(legacyKf, 'short');
  check(opened.head.passphrase && opened.keys.address === 'goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl', 'pinned 5e404a7 short-pw + 1char-pp keyfile');
  const chainId = new Uint8Array(32).fill(0x22), toAddr = new Uint8Array(32).fill(2);
  const tx = W.buildSend({ netId: 'goosecoin-3-test', chainId }, opened.keys, toAddr, 1000000n, 1000n, 0n);
  check(tx.tx.length === 2 * (89 + 1312 + 2420), 'pinned legacy keyfile builds signed send');
  const sigBytes = W.unhex(tx.tx.slice(-2 * 2420), 2420);
  const coreBytes = W.sendCore(opened.keys.addr, toAddr, 1000000n, 1000n, 0n);
  check(W.verify(opened.keys.pk, W.concat(chainId, coreBytes), sigBytes, new TextEncoder().encode('goosecoin-3-test/tx')), 'pinned legacy keyfile send signature verifies');
  W.wipeKeys(opened.keys);
}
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
// ---- the passphrases 1.0.5 takes, the short and the odd ones too, still give the same keys (goose-wallet/tests/core.rs)
{
  const v = JSON.parse(readFileSync(join(HERE, 'vectors', 'passphrases.json'), 'utf8')), w = h(v.words_bytes);
  for (const c of v.passphrases) {
    const k = W.keysFromWords(w, c.passphrase);
    check(W.hex(k.secret) === c.secret && k.address === c.addr, `older passphrase ${JSON.stringify(c.passphrase)}`);
  }
  const { keys } = W.openKeyfile(v.keyfile.file, v.keyfile.password);
  check(keys.address === v.keyfile.addr && W.hex(keys.words) === v.words_bytes, 'older key file with a short password');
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

console.log(`web wallet core: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
