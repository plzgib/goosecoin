// The Explorer's block reading against the chain's own block vectors, signed messages against the desktop wallet's
// fixed proof and rules, and the goose pool's numbers cut down as backend.rs does (its own tests, ported).
//
//   sh web/tests/run.sh          GOOSE_WRITE_VECTORS=1 also writes web/tests/vectors/web-messages.json again
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import * as W from '../src/wallet-core.js';
import * as R from '../src/reads.js';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '..', '..');
const VEC = join(ROOT, 'spec', 'vectors');
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const throws = (f, what) => { try { f(); check(false, what + ' (no error)'); } catch { ok++; } };
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// ---- blocks: every block vector of spec/vectors/cases. Each block's id is the hash of its header; a block the rules
// accept reads whole, its body matches the header's root, and its send ids are H("txid", core).
{
  const nets = {};
  for (const f of readdirSync(join(VEC, 'nets'))) { const n = JSON.parse(readFileSync(join(VEC, 'nets', f), 'utf8')); nets[f.replace(/\.json$/, '')] = n; }
  let accepted = 0, read = 0, refusedBody = 0, sends = 0;
  for (const f of readdirSync(join(VEC, 'cases'))) {
    for (const line of readFileSync(join(VEC, 'cases', f), 'utf8').trim().split('\n')) {
      const v = JSON.parse(line);
      if (!v.in || typeof v.in.block !== 'string' || !v.out || !v.out.block_id) continue;
      const net = nets[v.in.net];
      check(!!net && !(net.params.HEADER_FORMAT > 1), `${v.id}: a format-1 network`);
      const bytes = W.unhex(v.in.block);
      if (bytes.length >= R.HEADER_LEN) check(R.blockId(net.net_id, bytes.subarray(0, R.HEADER_LEN)) === v.out.block_id, `${v.id}: block id`);
      let b = null;
      try { b = R.readBlock(net.net_id, bytes); read++; } catch (e) { check(e instanceof Error, `${v.id}: a plain error`); }
      if (v.out.code === undefined) {
        accepted++;
        check(b && b.id === v.out.block_id, `${v.id}: an accepted block reads whole`);
        if (b) for (const t of b.txs) { sends++; check(/^[0-9a-f]{64}$/.test(t.id) && (t.kind === 'send' || t.kind === 'admin'), `${v.id}: tx`); }
      } else if (v.out.code === 'E_BODY_ROOT' && b === null) {
        refusedBody++;
      }
    }
  }
  check(accepted > 500 && sends > 50, `enough accepted blocks and sends (${accepted}, ${sends})`);
  console.log(`blocks: ${accepted} accepted vectors read whole (${sends} transactions), ${read} read in all, ${refusedBody} refused for their body root`);
}
// a block cut short, with bytes left over, or with its body changed does not read
{
  const v = readFileSync(join(VEC, 'cases', 'tx.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l))
    .find((x) => x.out && x.out.code === undefined && x.in.block.length > 2 * 3000);
  const net = JSON.parse(readFileSync(join(VEC, 'nets', v.in.net + '.json'), 'utf8')).net_id;
  const b = W.unhex(v.in.block);
  const r = R.readBlock(net, b);
  check(r.txs.length >= 1 && r.txs[0].kind === 'send', 'a send block');
  const t = R.txView(r.txs[0], r.height, r.id, (u) => W.showAmount(u, 100000000));
  check(t.from.startsWith('goose1') && t.to.startsWith('goose1') && /^\d+(\.\d+)?$/.test(t.amount_goose) && t.height === Number(r.height), 'a send as the Explorer shows it');
  throws(() => R.readBlock(net, b.subarray(0, b.length - 1)), 'cut short');
  throws(() => R.readBlock(net, W.concat(b, Uint8Array.of(0))), 'a byte left over');
  const changed = Uint8Array.from(b); changed[b.length - 1] ^= 1;
  throws(() => R.readBlock(net, changed), 'a changed signature');
  throws(() => R.readBlock('goosecoin-main', b), 'another network');
  throws(() => R.readBlock(net, b.subarray(0, 100)), 'shorter than a header');
  check(same(R.genesis({ chainId: 'ab', genesisTime: 5 }, false), { id: 'ab', height: 0, time: 5, miner: null, tx_count: 0 }), 'the first block');
}

// ---- signed messages: the desktop's fixed proof (secret 1, the 32 random bytes zero) comes out byte for byte
const secret = (n) => { const s = new Uint8Array(32); new DataView(s.buffer).setBigUint64(24, BigInt(n)); return s; };
const VECTOR_TEXT = 'GOOSECOIN Discord check: server 1576794895727992945, user 42, code 7f3a9c, until 2026-12-02 15:00 UTC';
{
  const file = readFileSync(join(ROOT, 'node', 'crates', 'goose-wallet', 'tests', 'vectors', 'signed-message-1.txt'), 'utf8').replace(/\r\n/g, '\n');
  const k1 = W.keysFromSecret(secret(1));
  check(W.signMessage(k1, VECTOR_TEXT, new Uint8Array(32)) === file, 'the desktop\'s fixed proof, byte for byte');
  const v = W.verifyMessage(file);
  check(v.message === VECTOR_TEXT && v.address === k1.address, 'the fixed proof checks');
  // pasted with Windows line ends, blanks, and chat text around it
  const k = W.keysFromSecret(secret(7)), other = W.keysFromSecret(secret(8));
  const proof = W.signMessage(k, 'I hold this wallet 🪿');
  check(W.verifyMessage(`here you go:\r\n\r\n${proof.replace(/\n/g, '  \r\n')}\r\nthanks`).message === 'I hold this wallet 🪿', 'a pasted proof');
  const p2 = W.signMessage(k, 'code 1234'), theirs = W.signMessage(other, 'code 1234');
  const lineOf = (p, s) => p.split('\n').find((l) => l.startsWith(s));
  throws(() => W.verifyMessage(p2.replace('code 1234', 'code 1235')), 'another text');
  throws(() => W.verifyMessage(p2.replace(k.address, other.address)), 'another address');
  throws(() => W.verifyMessage(p2.replace(lineOf(p2, 'key: '), lineOf(theirs, 'key: '))), 'another key');
  throws(() => W.verifyMessage(p2.replace(lineOf(p2, 'sig: '), lineOf(p2, 'sig: ') + '\n' + lineOf(p2, 'sig: '))), 'a field twice');
  throws(() => W.verifyMessage(p2.replace(lineOf(p2, 'sig: '), lineOf(p2, 'sig: ') + '\nnet: x')), 'an unknown field');
  throws(() => W.verifyMessage(p2.replace('-----END GOOSECOIN SIGNED MESSAGE-----', '')), 'no end');
  throws(() => W.verifyMessage(p2.replace('code 1234', 'code\n1234')), 'two lines');
  throws(() => W.verifyMessage(p2.replace(k.address, k.address.toUpperCase())), 'an uppercase address');
  throws(() => W.verifyMessage(p2.replace(k.address, W.hex(k.addr))), 'a hex address');
  // a send's signature is never a message's, nor the other way round (the context is signed too)
  const m = W.messageBytes('pay me');
  check(!W.verify(k.pk, m, W.sign(k, m, new TextEncoder().encode('goosecoin-main/tx')), W.MSG_CONTEXT), 'a send context is not a message');
  check(!W.MSG_CONTEXT.includes(0x2f), 'the message context has no /');
  // base64 as RFC 4648 §10, and strict
  for (const [raw, e] of [['', ''], ['f', 'Zg=='], ['fo', 'Zm8='], ['foo', 'Zm9v'], ['foob', 'Zm9vYg=='], ['fooba', 'Zm9vYmE='], ['foobar', 'Zm9vYmFy']]) {
    check(W.b64encode(new TextEncoder().encode(raw)) === e && new TextDecoder().decode(W.b64decode(e)) === raw, 'base64 ' + e);
  }
  for (const b of ['Zg=', 'Zg', 'Zh==', 'Z===', 'Zg==Zg==', 'Zm9v Yg==', 'Zm9-']) check(W.b64decode(b) === null, 'strict base64 ' + b);
}
// the text rules, as message.rs text_ok; these cases go to the desktop's own test too (web-messages.json)
const TEXTS = ['GOOSECOIN Discord check 7f3a', 'héllo 🪿', 'a'.repeat(1024), 'é'.repeat(512), '鹅'.repeat(341), '', ' x', 'x ', 'a\nb',
  'a\tb', 'a\u2028b', 'a\u202eb', '\ufeffx', 'x\ufeff', '-----BEGIN', 'a'.repeat(1025), 'é'.repeat(513), 'x\u3000', '\u00a0x', 'x\u0085',
  'a\u0085b', 'a\u180eb', 'a\u200bb', 'a\u2066b', 'a\u061cb', 'a\u007fb', 'a\u009fb', 'a\u00a0b', 'x\u205f', '\u1680x', 'a b', 'a--b', '-x', '----x'];
const textOk = (t) => { try { W.messageTextOk(t); return true; } catch { return false; } };
check(textOk(TEXTS[0]) && textOk('a'.repeat(1024)) && !textOk('a'.repeat(1025)) && !textOk('x\u3000') && textOk('a\u00a0b') && !textOk('x\ufeff'), 'text rules');
throws(() => W.messageTextOk('a\ud800b'), 'a lone surrogate half');
throws(() => W.signMessage(W.keysFromSecret(secret(2)), 'two\nlines'), 'sign refuses two lines');
{
  const path = join(HERE, 'vectors', 'web-messages.json');
  if (process.env.GOOSE_WRITE_VECTORS === '1') {
    const proofs = [[3, 'web wallet proof 1'], [4, 'Ganso Ñandú 鹅 🪿'], [5, 'é'.repeat(512)]].map(([n, t]) => {
      const k = W.keysFromSecret(secret(n));
      return { secret: n, address: k.address, text: t, proof: W.signMessage(k, t) };
    });
    writeFileSync(path, JSON.stringify({ proofs, texts: TEXTS.map((t) => ({ text: t, ok: textOk(t) })) }, null, 1) + '\n');
  }
  const saved = JSON.parse(readFileSync(path, 'utf8'));
  check(saved.proofs.length >= 3 && saved.proofs.every((p) => W.verifyMessage(p.proof).address === p.address
    && W.keysFromSecret(secret(p.secret)).address === p.address), 'the saved web proofs check');
  check(same(saved.texts, TEXTS.map((t) => ({ text: t, ok: textOk(t) }))), 'the saved text cases are this code\'s verdicts');
}

// ---- the goose pool's numbers (backend.rs pool_* and its tests)
const hexA = '00'.repeat(32), me = W.encodeAddress(new Uint8Array(32));
const extras = (p, mine = null) => R.poolStats({ pool: p }, mine);
{
  const n = (v) => R.cleanName(v);
  check(n('Goose Fan') === 'Goose Fan' && n('Ganso Ñandú 鹅') === 'Ganso Ñandú 鹅', 'names of every script');
  check(n('<img src=x onerror=alert(1)>') === '<img src=x onerror=alert(1)>', 'kept as text: the screens escape it');
  check(n('ab\u202ecd\u200be\u2066f\u{e0041}g\u00adh\u0000i\ufeffj') === 'abcdefghij', 'hidden characters go');
  check(n('  a \t\n  b\u2028c\u3000 ') === 'a b c', 'spacing becomes one space');
  check(Array.from(n('x'.repeat(500) + ' tail')).length === R.POOL_NAME_CHARS, 'cut to 40');
  check(Array.from(n('é'.repeat(100))).length === R.POOL_NAME_CHARS, 'counted in characters');
  check(n('a'.repeat(39) + '  b') === 'a'.repeat(39), 'no space left at the cut');
  for (const b of [null, '', '   ', '\u200b\u202e', 5, ['a'], { a: 1 }, '\u2800\u2800', '\u0301\u0301']) check(n(b) === null, 'no name ' + JSON.stringify(b));
  check(n('a\ue000b\ufffcc\u{f0000}d') === 'abcd', 'private use and specials go');
  check(n('e' + '\u0301'.repeat(30) + 'x') === 'e\u0301\u0301x', 'two marks a letter');
  check(n('a\ud800b') === 'ab', 'a lone surrogate half goes');

  let ws = Array.from({ length: 150 }, (_, i) => ({ gpu: `G${i}`, credit_hour: i }));
  ws.splice(3, 0, 'junk'); ws.push(null);
  const p = R.poolScience({ ready: true, time: 1796000100, updated: 1796000200, count: 7, workers: ws });
  check(p.workers.length === 100 && p.workers[0].gpu === 'G149' && p.workers[99].gpu === 'G50' && p.count === 100, 'science: cut, sorted, counted');
  const big = R.poolScience({ ready: true, count: 4000, workers: [{ credit_hour: 1 }] });
  check(big.count === 4000 && big.workers.length === 1, 'science: the pool\'s count');
  const t = 1796000000;
  const l = R.poolScience({ ready: true, time: t, workers: [{ first_seen: 2 ** 53 - 1, last_seen: t + 86400 }, { first_seen: t + 86401 }] }).workers;
  check(l[0].first_seen === null && l[1].first_seen === null && l[0].last_seen === t + 86400, 'science: days after the pool\'s clock read unknown');
  check(same(R.poolScience({ ready: true, workers: 'nope' }).workers, []), 'science: no list');
  const w = R.poolScience({ ready: true, workers: [{ gpu: 'NVIDIA GeForce RTX 4070', credit: 5120, credit_hour: 812.349, last_seen: 1796000000, id: 7, name: 'x', cpid: 'ab' }] }).workers[0];
  check(same(w, { name: 'x', gpu: 'NVIDIA GeForce RTX 4070', credit: 5120, credit_hour: 812.3, last_seen: 1796000000, first_seen: null }), 'a science GPU');
  for (const g of ['RTX\u202e4070', 'RTX\u200b4070', 'café', 'A\nB', '<b>x</b>', 'x\ufeff']) check(R.poolScience({ ready: true, workers: [{ gpu: g }] }).workers[0].gpu === null, 'gpu refused ' + JSON.stringify(g));
  check(R.poolScience({ ready: true, workers: [{ gpu: ' RTX 4090\u00a0' }] }).workers[0].gpu === 'RTX 4090', 'gpu trimmed');
  for (const b of [0, -5, '1795996800', 1.5]) check(R.poolScience({ ready: true, workers: [{ first_seen: b }] }).workers[0].first_seen === null, 'no day ' + b);

  const mm = (o) => R.poolStats({ miners: [{ addr: hexA, ...o }] }, null).list[0];
  check(mm({ hashrate: 1234.5 }).hashrate === 1234.5 && mm({ cut: 0.25 }).cut === 0.25, 'a miner\'s speed and cut');
  for (const o of [{}, { hashrate: null }, { hashrate: 'fast' }, { hashrate: -1 }]) check(mm(o).hashrate === null, 'no speed ' + JSON.stringify(o));
  for (const o of [{}, { cut: null }, { cut: 'half' }, { cut: -0.1 }, { cut: 1.5 }]) check(mm(o).cut === null, 'no cut ' + JSON.stringify(o));
  const many = Array.from({ length: 250 }, () => ({ addr: '11'.repeat(32) })).concat([{ addr: hexA }, { addr: '<x>' }]);
  const s = R.poolStats({ miners: many }, me);
  check(s.list.length === 201 && s.list[200].you === true, 'up to 200 miners, and always this wallet\'s line');

  const hours = Array.from({ length: 30 }, (_, i) => ({ t: 1700000000 + i * 3600, seconds: 3600, work: 5e6, blocks: 1, expected: 0.5 }));
  const blocks = Array.from({ length: 12 }, (_, i) => ({ height: i + 1, time: 1700000000, addr: hexA, effort: 0.8, reward: 220000000 }));
  const r = extras({ reward: 220000000, miners_part: 43560000, hours, luck_24h: { blocks: 3, expected: 2.5 }, recent_blocks: blocks,
    paid_today: { blocks: 2, miners: 87120000 }, vault: { height: 48120, time: 1700000000, set_aside: 53400000 } }, me);
  check(r.reward === 220000000 && r.miners_part === 43560000 && r.hours.length === 25 && r.hours[24].t === 1700000000 + 29 * 3600, 'history: the newest 25 hours');
  check(same(r.luck_24h, { blocks: 3, expected: 2.5 }) && r.recent_blocks.length === 10 && r.recent_blocks[0].height === 1 && r.recent_blocks[0].you === true, 'luck and blocks');
  check(same(r.paid_today, { blocks: 2, miners: 87120000 }) && same(r.vault, { height: 48120, time: 1700000000, set_aside: 53400000 }), 'paid and vault');
  check(extras({ vault: { height: 5, time: 6, set_aside: 0 } }).vault.set_aside === 0, 'nothing set aside is a real 0');
  const old = extras({ hashrate: 5 });
  check(old.reward === null && old.miners_part === null && old.luck_24h === null && old.paid_today === null && old.vault === null && old.dev_share === null
    && same(old.hours, []) && same(old.recent_blocks, []) && old.hashrate === 5, 'an older pool');
  const h = extras({ reward: 'lots', miners_part: -5, luck_24h: '<b>luck</b>', paid_today: [1], vault: { height: 'x', time: 5, set_aside: 1 },
    hours: [{ t: 'now', seconds: 3600, work: 1 }, { t: 5, seconds: 0, work: 1 }, { t: 5, seconds: 99999, work: 1 }, { t: 5, seconds: 60, work: -1 },
      { t: 5, seconds: 60, work: 1e300 }, 'x', null, { t: 5, seconds: 60, work: 7, blocks: 'many', expected: '<i>' }],
    recent_blocks: [{ height: 1, addr: '<script>', effort: 1 }, { height: 0, addr: hexA }, { addr: hexA }, 7, { height: 9, time: 'x', addr: hexA, effort: -3, reward: 1.5 }] });
  check(h.reward === null && h.miners_part === null && h.luck_24h === null && h.paid_today === null && h.vault === null, 'hostile extras dropped');
  check(same(h.hours, [{ t: 5, seconds: 60, work: 7, blocks: 0, expected: 0 }]), 'hostile hours dropped');
  check(same(h.recent_blocks.map((b) => [b.height, b.time, b.effort, b.reward]), [[9, 0, null, null]]), 'hostile blocks dropped');
  check(!JSON.stringify(h).includes('<'), 'nothing of the pool\'s markup passes');
  for (const v of ['<b>v</b>', [1], { height: 1, time: 2, set_aside: -4 }, { height: 1, time: 2, set_aside: '<i>' }, { height: 1, time: 2 }, { height: 1, set_aside: 5 }, { height: 1, time: 2, set_aside: 1.5 }]) {
    check(extras({ vault: v }).vault === null, 'no vault ' + JSON.stringify(v));
  }
  check(extras({ dev_share: false }).dev_share === false && extras({ dev_share: 'no' }).dev_share === null, 'dev share');

  const team = R.poolTeam({ ready: true, rank: 30, rank_recent: 12, teams: 80, credit: 1e6, recent_credit: 5000, gap_ahead: 40, created: 'x', updated: 9,
    first: { day: 20000, rank: 37, teams: 80, credit: 5 }, history: [...Array.from({ length: 70 }, (_, i) => ({ day: 20000 + i, rank: 30, teams: 80, credit: i })), { day: 0, rank: 1 }],
    ladder: [...Array.from({ length: 35 }, (_, i) => ({ rank: i + 1, name: i === 0 ? 'Top\u202eTeam' : `T${i}`, credit: 100 - i, recent_credit: 1, us: i === 29 })), 'x'] });
  check(team.history.length === 60 && team.history[59].day === 20069 && team.gap_ahead === 40 && team.created === null && team.first.rank === 37, 'team history and numbers');
  check(team.ladder.length === 30 && team.ladder[0].name === 'TopTeam' && team.ladder[29].us === true, 'the ladder: 30 at most, names cleaned');
  check(same(R.poolTeam({ ready: true, ladder: [{ rank: 0 }, { rank: 3, name: 7, us: 'yes' }] }).ladder, [{ rank: 3, name: null, credit: 0, recent_credit: 0, us: false }]), 'a hostile ladder');
}

console.log(`web wallet reads: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
