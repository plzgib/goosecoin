// The Explorer's block reading against the chain's own block vectors, signed messages against the desktop wallet's
// fixed proof and rules, and the goose pool's numbers cut down as backend.rs does (its own tests, ported).
//
//   sh web/tests/run.sh          GOOSE_WRITE_VECTORS=1 also writes web/tests/vectors/web-messages.json again
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import * as W from '../src/wallet-core.js';
import * as R from '../src/reads.js';
import { blockMaker } from './blocks.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '..', '..');
const VEC = join(ROOT, 'spec', 'vectors');
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const throws = (f, what) => { try { f(); check(false, what + ' (no error)'); } catch { ok++; } };
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// ---- blocks: every block vector of spec/vectors/cases. Each block's id is the hash of its header; a block the rules
// accept reads whole (its body matches the header's root, its content is in range); a block refused for its framing
// (E_BODY), its body root or its content (E_CANON) does not; one refused later, for its sends or state, reads.
const limitsOf = (net) => ({ maxSplit: +net.params.MAX_SPLIT, maxTxs: +net.params.MAX_TXS, maxWeight: +net.params.MAX_WEIGHT,
  maxSnapConfirms: +net.params.MAX_SNAP_CONFIRMS, maxSnapEntries: +net.params.MAX_SNAP_ENTRIES, projects: [1] });
{
  const nets = {};
  for (const f of readdirSync(join(VEC, 'nets'))) { const n = JSON.parse(readFileSync(join(VEC, 'nets', f), 'utf8')); nets[f.replace(/\.json$/, '')] = n; }
  let accepted = 0, read = 0, refusedBody = 0, sends = 0, canon = 0, later = 0;
  for (const f of readdirSync(join(VEC, 'cases'))) {
    for (const line of readFileSync(join(VEC, 'cases', f), 'utf8').trim().split('\n')) {
      const v = JSON.parse(line);
      if (!v.in || typeof v.in.block !== 'string' || !v.out || !v.out.block_id) continue;
      const net = nets[v.in.net];
      check(!!net && !(net.params.HEADER_FORMAT > 1), `${v.id}: a format-1 network`);
      const bytes = W.unhex(v.in.block);
      if (bytes.length >= R.HEADER_LEN) check(R.blockId(net.net_id, bytes.subarray(0, R.HEADER_LEN)) === v.out.block_id, `${v.id}: block id`);
      let b = null;
      try { b = R.readBlock(net.net_id, bytes, limitsOf(net)); read++; } catch (e) { check(e instanceof Error, `${v.id}: a plain error`); }
      if (v.out.code === undefined) {
        accepted++;
        check(b && b.id === v.out.block_id, `${v.id}: an accepted block reads whole`);
        if (b) for (const t of b.txs) { sends++; check(/^[0-9a-f]{64}$/.test(t.id) && (t.kind === 'send' || t.kind === 'admin'), `${v.id}: tx`); }
      } else if (['E_BODY', 'E_BODY_ROOT', 'E_CANON'].includes(v.out.code)) {
        check(b === null, `${v.id}: refused (${v.out.code})`);
        if (v.out.code === 'E_CANON') canon++; else refusedBody++;
      } else if (/^E_(TX_|SNAP_|STATE_ROOT|ADMIN_|NEW_MEMBERS)/.test(v.out.code)) {
        later++;
        check(b !== null, `${v.id}: refused later (${v.out.code}), so it reads`);
      }
    }
  }
  check(accepted > 500 && sends > 50 && canon > 100 && later > 100, `enough blocks of each kind (${accepted}, ${sends}, ${canon}, ${later})`);
  console.log(`blocks: ${accepted} accepted read whole (${sends} transactions); ${canon} refused for content and ${refusedBody} for framing or body root; ${later} refused later read`);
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

// ---- the Explorer's commands against a made-up node: what it answers, and how it is caught when it lies
{
  const v = readFileSync(join(VEC, 'cases', 'tx.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l))
    .find((x) => x.out && x.out.code === undefined && x.in.block.length > 2 * 3000);
  const netId = JSON.parse(readFileSync(join(VEC, 'nets', v.in.net + '.json'), 'utf8')).net_id;
  const real = R.readBlock(netId, W.unhex(v.in.block));
  const H = Number(real.height), send = real.txs[0].id;
  const run = async (f) => { try { return await f(); } catch (e) { return 'error: ' + e.message; } };
  const node = (o = {}) => {
    const asked = [];
    const blockAt = (h) => (h === H ? { id: real.id, block: v.in.block, confirmations: '3' } : null);
    const io = { net: netId, chainId: 'cd'.repeat(32), genesisTime: 7, show: (u) => W.showAmount(u, 100000000), tip: async () => o.tip ?? H,
      get: async (p) => { asked.push(p); if (p.startsWith('/api/tx')) return o.tx ?? { status: 'mined', block: real.id, height: String(H), confirmations: '+004' }; throw new Error('no'); },
      getOrNone: async (p) => {
        asked.push(p);
        const q = new URLSearchParams(p.split('?')[1]);
        if (o.block) return o.block(q);
        if (q.has('height')) return blockAt(+q.get('height'));
        return q.get('id') === real.id ? blockAt(H) : null;
      } };
    return { ex: R.explorer(io), asked };
  };
  const { ex } = node();
  const one = await ex.block({ height: H });
  check(one.id === real.id && one.confirmations === 3 && one.txs[0].id === send, 'chain.block by height');
  check((await ex.block({ id: real.id.toUpperCase() })).height === H, 'chain.block by id (any case)');
  check(same(await ex.block({ height: 0 }), R.genesis({ chainId: 'cd'.repeat(32), genesisTime: 7 }, true)), 'chain.block 0 is the first block');
  check((await run(() => ex.block({ height: H + 1 }))) === 'error: No such block on the chain.', 'a block the node does not have');
  for (const [a, want] of [[{}, 'give the height or the id'], [{ height: 1, id: 'ab' }, 'give the height or the id'], [{ height: -1 }, 'whole number'],
    [{ height: 2 ** 60 }, 'whole number'], [{ height: 1e21 }, 'whole number'], [{ id: null }, '64 letters'], [{ id: 'xyz' }, '64 letters']]) {
    check((await run(() => ex.block(a))).includes(want), 'chain.block refuses ' + JSON.stringify(a));
  }
  const tx = await ex.tx({ id: send });
  check(tx.status === 'mined' && tx.block === real.id && tx.confirmations === 4 && tx.time === Number(real.time), 'chain.tx: mined ("+004" confirmations read as 4)');
  check(same(await node({ tx: { status: 'waiting' } }).ex.tx({ id: send }), { id: send, status: 'waiting' }), 'chain.tx: waiting');
  check(same(await node({ tx: { status: 'what' } }).ex.tx({ id: send }), { id: send, status: 'unknown' }), 'chain.tx: unknown');
  check((await run(() => ex.tx({ id: 'ab'.repeat(32) }))).includes('does not hold this send'), 'chain.tx: a block without the send');
  check((await run(() => node({ tx: { status: 'mined', block: 'ef'.repeat(32) } }).ex.tx({ id: send }))).includes('no longer on the chain'), 'chain.tx: a block that is gone');
  // lies: another id, another height, not hex, a changed byte
  const lie = (f) => node({ block: (q) => f(q) }).ex;
  check((await run(() => lie(() => ({ id: 'ab'.repeat(32), block: v.in.block })).block({ height: H }))).includes('not the one asked for'), 'a wrong id is caught');
  check((await run(() => lie(() => ({ id: real.id, block: v.in.block })).block({ height: H + 5 }))).includes('not the one asked for'), 'a wrong height is caught');
  check((await run(() => lie(() => ({ id: real.id, block: v.in.block })).block({ id: 'ab'.repeat(32) }))).includes('not the one asked for'), 'a block other than the one named is caught');
  check((await run(() => lie(() => ({ id: real.id, block: v.in.block.toUpperCase() })).block({ height: H }))).includes('not hex'), 'upper-case hex is refused');
  const flipped = v.in.block.slice(0, -2) + (v.in.block.endsWith('00') ? '01' : '00');
  check((await run(() => lie(() => ({ id: real.id, block: flipped })).block({ height: H }))).includes('does not read'), 'a changed send is caught');
  check((await run(() => lie(() => ({ id: 5, block: v.in.block })).block({ height: H }))).includes('no block id'), 'no id');
  // the list: newest first, it ends at the first block the node lacks, four asked at a time
  const lst = node({ tip: H + 2 });
  const l = await lst.ex.blocks({ count: 5 });
  check(l.blocks.length === 0 && l.next_before === null, 'a list ends at the first block the node lacks');
  const l2 = await node({ tip: H }).ex.blocks({ count: 1 });
  check(l2.blocks.length === 1 && l2.blocks[0].id === real.id && l2.next_before === H, 'a list of one');
  check((await run(() => node({ tip: H + 1, block: () => { throw new Error('the node refused: busy'); } }).ex.blocks({ count: 2 }))).includes('busy'), 'a refusal inside the list is an error');
  const g = await node({ tip: 2, block: (q) => ({ id: 'x', block: '00' }) }).ex.blocks({ before: 1 });
  check(g.blocks.length === 1 && g.blocks[0].height === 0 && g.next_before === null, 'the list reaches the first block');
  for (const a of [{ count: 0 }, { count: 21 }, { count: 2.5 }, { before: 0 }, { before: 2 ** 60 }]) check((await run(() => node().ex.blocks(a))).startsWith('error'), 'chain.blocks refuses ' + JSON.stringify(a));
}

// ---- chain.address against a made-up node: a block's own bytes with other sends put in, and a header that names them
{
  const NET = 'goosecoin-3-addr-test', A = (n) => new Uint8Array(32).fill(n), g1 = (n) => W.encodeAddress(A(n));
  const make = blockMaker(NET);
  const COIN = 100000000;
  const address = async (args, { blocks = {}, heights = Object.keys(blocks).map(Number).sort((a, b) => b - a), old = false, acc = {} } = {}) => {
    const asked = [];
    const ex = R.explorer({ net: NET, chainId: 'cd'.repeat(32), genesisTime: 7, show: (u) => W.showAmount(u, COIN), tip: async () => 100, get: async () => { throw new Error('no'); },
      account: async (a) => ({ height: 100, balance: 5n * 100000000n, locked: 150000000n, sends: 4n, ...acc }),
      getOrNone: async (p) => {
        asked.push(p);
        const q = new URLSearchParams(p.split('?')[1]);
        if (p.startsWith('/api/history')) return old ? null : { heights: heights.map(String).filter((h) => !q.has('before') || +h < +q.get('before')).slice(0, 50) };
        return blocks[q.get('height')] || null;
      } });
    try { return { asked, ...await ex.address(args) }; } catch (e) { return { asked, error: e.message }; }
  };
  const me = g1(2);
  const r = await address({ addr: me }, { blocks: { 40: make(40, [[3, 2, COIN], [3, 4, 9 * COIN], [2, 4, 2 * COIN]]), 45: make(45, [[2, 3, 5 * COIN]]) } });
  check(same(r.sends.map((t) => [t.height, t.from, t.to, t.amount_goose]), [[45, me, g1(3), '5'], [40, me, g1(4), '2'], [40, g1(3), me, '1']]), 'chain.address: its own sends only, newest first');
  check(r.address === me && r.name === null && r.balance_goose === '5' && r.locked_goose === '1.5' && r.sends_made === 4 && r.height === 100 && r.history === true && r.next_before === null, 'chain.address: what it holds');
  check(r.sends[0].time === 1700000045 && r.sends[0].confirmations === 2 && r.sends[0].fee_goose === '0.01' && /^[0-9a-f]{64}$/.test(r.sends[0].id), 'chain.address: each send in full');
  // lies
  const spliced = await address({ addr: me }, { blocks: { 40: make(40, [[3, 2, 100 * COIN]], [[3, 2, COIN]]) } });
  check(/does not read/.test(spliced.error), 'chain.address: a block with other sends than its header names is refused');
  check(/not the one asked for/.test((await address({ addr: me }, { heights: [40], blocks: { 40: make(41, [[3, 2, COIN]]) } })).error), 'chain.address: a block of another height is refused');
  for (const heights of [[40, 40], [30, 40], [40, 0], ['x'], [-4]]) check(/history does not read/.test((await address({ addr: me }, { heights })).error), `chain.address refuses the list ${heights}`);
  check((await address({ addr: me }, { heights: [40] })).sends.length === 0, 'a listed block that left the chain gives no send');
  // pages: 25 blocks at most, or until 25 sends are there
  const many = (n) => Object.fromEntries(Array.from({ length: 60 }, (_, i) => [i + 1, make(i + 1, Array(n).fill([3, 2, 1]))]));
  const ones = many(1), p1 = await address({ addr: me }, { blocks: ones }), p2 = await address({ addr: me, before: p1.next_before }, { blocks: ones }), p3 = await address({ addr: me, before: p2.next_before }, { blocks: ones });
  check(same([p1, p2, p3].map((p) => [p.sends.length, p.sends[0].height, p.next_before]), [[25, 60, 36], [25, 35, 11], [10, 10, null]]), 'chain.address: pages follow on');
  check(p1.asked.length === 26 && /^\/api\/history\?addr=(02){32}$/.test(p1.asked[0]) && p2.asked[0].endsWith('&before=36'), 'chain.address: one list and 25 blocks asked');
  const full = await address({ addr: me }, { blocks: many(20) });
  check(full.sends.length === 40 && full.next_before === 59, 'chain.address: the block that fills the page ends it');
  const bare = await address({ addr: me, before: 1 }, { blocks: ones });
  check(bare.sends.length === 0 && bare.asked.length === 1 && bare.balance_goose === '5', 'before 1 is the balance alone: no block is read');
  // a node from before 1.0.6; an address no one has used; the chain's own; not an address
  const old = await address({ addr: me }, { old: true });
  check(old.history === false && old.balance_goose === '5' && same(old.sends, []) && old.next_before === null, 'chain.address: an old node has no history, the balance shows');
  const none = await address({ addr: me.toUpperCase() }, { acc: { balance: 0n, locked: 0n, sends: 0n } });
  check(none.address === me && none.balance_goose === '0' && none.locked_goose === '0' && none.sends_made === 0 && same(none.sends, []) && none.history, 'chain.address: never used');
  const own = (n) => { const a = new Uint8Array(32); a[31] = n; return W.encodeAddress(a); };
  check(same(await Promise.all([0, 1, 2, 3].map(async (n) => (await address({ addr: own(n) })).name)), ['burn', 'pool', 'vault', null]), 'chain.address: the names of the chain\'s own addresses');
  for (const [a, want] of [[{}, 'addr is missing'], [{ addr: '02'.repeat(32) }, 'starts with goose1'], [{ addr: me.slice(0, -1) + (me.endsWith('q') ? 'p' : 'q') }, 'typo'], [{ addr: me, before: 0 }, 'above 0'], [{ addr: me, before: 2.5 }, 'above 0']]) {
    const e = await address(a); check((e.error || '').includes(want) && e.asked.length === 0, 'chain.address refuses ' + JSON.stringify(a));
  }
  // chain.stats, with the numbers of explorer.rs's own test: told only where they add up; the hash rate is from the newest block's header
  const T = { mined: '7881415783460', next_reward: '218063185' }, DAY = { complete: true, mined: '7881415783460', burned_all: '2549302117906', circulating: '5332113665554', txs_today: '319', sent_today: '388959437144', fees_today: '319015922', burned_today: '31499676452' };
  const tip = make(40, [], [], Uint8Array.of(1, ...A(0).subarray(1))), stats = async (raw = {}, day = DAY, b = tip) => { try { return await R.explorer({ net: NET, show: (u) => W.showAmount(u, COIN), status: async () => ({ height: 40, raw: { ...T, tip: tip.id, ...raw } }), get: async () => { if (!day) throw new Error('busy'); return day; }, getOrNone: async () => b }).stats(); } catch (e) { return { error: e.message }; } };
  check(same(await stats(), { height: 40, hashrate: 8, mined_goose: '78814.1578346', max_goose: '10000000', next_reward_goose: '2.18063185', burned_goose: '25493.02117906', today: { complete: true, sends: 319, sent_goose: '3889.59437144', fees_goose: '3.19015922', burned_goose: '314.99676452' } }), 'chain.stats: ' + JSON.stringify(await stats()));
  for (const o of [{ circulating: '5332113665555' }, { burned_all: '9999999999999' }, { txs_today: 319 }, { sent_today: '-1' }]) { const s = await stats({}, { ...DAY, ...o }); check(s.today === null && s.burned_goose === null && s.mined_goose === '78814.1578346', 'chain.stats: a day that does not add up is not told: ' + JSON.stringify(o)); }
  check((await stats({}, null)).today === null && (await stats({}, DAY, null)).hashrate === null, 'chain.stats: a node that is still counting; a newest block that left the chain');
  for (const o of [{ mined: '7881415783461000' }, { next_reward: '218063186' }, { next_reward: 'x' }]) check((await stats(o)).error === "the node's totals don't add up", 'chain.stats refuses ' + JSON.stringify(o));
  check(/not the one asked for/.test((await stats({}, DAY, make(41, []))).error), 'chain.stats: another block than the newest');
  // a block's page: how the miners' part is shared; a send's page: its place
  const b40 = make(40, [[3, 2, 1], [3, 4, 2]]), ex = R.explorer({ net: NET, chainId: 'cd'.repeat(32), genesisTime: 7, show: (u) => W.showAmount(u, COIN), get: async () => ({ status: 'mined', block: b40.id, confirmations: '1' }), getOrNone: async () => b40 });
  const d = await ex.block({ height: 40 });
  check(same(d.split, [{ address: g1(5), weight: 3 }, { address: g1(6), weight: 1 }]), 'chain.block: the split');
  const t = await ex.tx({ id: d.txs[1].id });
  check(t.place === 2 && t.tx_count === 2, 'chain.tx: its place in the block');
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
// A good proof changed in the ways a paste can change it: the desktop must give the same yes or no (web_message.rs)
function proofCases(p) {
  const line = (s) => p.split('\n').find((l) => l.startsWith(s));
  const addr = line('address: ').slice(9), key = line('key: '), sig = line('sig: ');
  const swap = (a, b) => p.replace(a, b);
  const cases = [p, p.replace(/\n/g, '\r\n'), 'chat\n\n' + p + 'more chat', p.replace(/\n/g, '  \n'), swap(sig, '\n' + sig), p.trimEnd(),
    swap(addr, addr.toUpperCase()), swap(addr, W.hex(W.decodeAddress(addr))), swap(sig, sig + '\n' + sig), swap(sig, sig + '\nnet: x'),
    swap(sig, sig.slice(0, -2) + '=='), swap(key, key.replace('key: ', 'key:   ')), swap(key, 'key: ' + key.slice(5, 20) + ' ' + key.slice(20)),
    swap(line('address: '), 'address: '), swap(line('address: '), 'address:'), p.replace('-----END', '-----end'), 'x\n-----BEGIN GOOSECOIN SIGNED MESSAGE-----\n',
    '-----BEGIN GOOSECOIN SIGNED MESSAGE-----\n' + p, swap('-----BEGIN SIGNATURE-----', '-----BEGIN SIGNATURE----- '), swap(sig, 'sig : ' + sig.slice(5)),
    swap(sig, 'Sig: ' + sig.slice(5)), swap(sig, sig + '\u3000'), swap(sig, sig + '\ufeff'), swap(key, key.replace(/A/, 'B'))];
  return cases.map((c) => { try { W.verifyMessage(c); return { proof: c, ok: true }; } catch { return { proof: c, ok: false }; } });
}
// every code point Rust counts as white space, and as a control character
const spaces = () => { const out = []; for (let c = 0; c <= 0x10ffff; c++) if (W.isRustSpace(c)) out.push(c); return out; };
const controls = () => { const out = []; for (let c = 0; c <= 0x10ffff; c++) if (!(c >= 0xd800 && c <= 0xdfff) && /\p{Cc}/u.test(String.fromCodePoint(c))) out.push(c); return out; };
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
    writeFileSync(path, JSON.stringify({ proofs, texts: TEXTS.map((t) => ({ text: t, ok: textOk(t) })), proof_cases: proofCases(proofs[0].proof),
      spaces: spaces(), controls: controls() }, null, 1) + '\n');
  }
  const saved = JSON.parse(readFileSync(path, 'utf8'));
  check(saved.proofs.length >= 3 && saved.proofs.every((p) => W.verifyMessage(p.proof).address === p.address
    && W.keysFromSecret(secret(p.secret)).address === p.address), 'the saved web proofs check');
  check(same(saved.texts, TEXTS.map((t) => ({ text: t, ok: textOk(t) }))), 'the saved text cases are this code\'s verdicts');
  check(same(saved.proof_cases, proofCases(saved.proofs[0].proof)) && saved.proof_cases.filter((c) => c.ok).length >= 4, 'the saved proof cases are this code\'s verdicts');
  check(same(saved.spaces, spaces()) && same(saved.controls, controls()), 'the saved space and control tables are this code\'s');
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

// ---- explorer.read: what may be asked of an explorer server, and what of its answer comes through (its own answers, cut short)
{
  const REAL = JSON.parse(readFileSync(join(HERE, 'vectors', 'explorer.json'), 'utf8')), A = REAL.address.addr, asked = [];
  const read = async (args, o, status = 200) => { try { return await R.explorerRead(args, async (path) => { asked.push(path); return { status, o }; }); } catch (e) { return 'error: ' + e.message; } };
  const q = { address: { addr: A }, 'address-receiver': { addr: REAL['address-receiver'].addr }, 'address-vault': { addr: REAL['address-vault'].addr }, history: { addr: A }, 'history-science': { addr: A, kind: 'science' }, 'history-mined': { addr: A, kind: 'mined', before: '37641060352' },
    'history-vault': { addr: REAL['address-vault'].addr }, 'days-address': { addr: A }, 'block-split': { height: 36000 }, 'block-payout': { height: 34560 }, blocks: { before: 36001 } };
  const { ok: _, ...overview } = REAL.overview;
  check(same(Object.entries(await read({ what: 'overview' }, REAL.overview)).sort(), Object.entries(overview).sort()), 'the overview, whole');
  for (const [k, o] of Object.entries(REAL)) {
    const v = await read({ what: k.split('-')[0], ...q[k] }, o), list = Object.keys(o).find((x) => Array.isArray(o[x]));
    check(typeof v === 'object' && (!list || (v[list].length === o[list].length && v[list].every((r, i) => same(Object.entries(r).sort(), Object.entries(o[list][i]).sort())))), 'a real answer comes through: ' + k + ' ' + (v.slice ? v : ''));
  }
  check(asked.includes('/api/explorer/overview') && asked.includes('/api/explorer/block?height=36000') && asked.includes(`/api/explorer/history?addr=${A}&kind=mined&before=37641060352`), 'the paths asked');
  // refused before anything is asked
  asked.length = 0;
  for (const [a, says] of [[{ what: '../status' }, 'what is one of'], [{}, 'what is one of'], [{ what: 'constructor' }, 'what is one of'], [{ what: 'top', addr: A }, 'takes no addr'], [{ what: 'address' }, 'addr is missing'], [{ what: 'block' }, 'height is missing'],
    [{ what: 'address', addr: 'goose1x&kind=in' }, 'typo'], [{ what: 'address', addr: '02'.repeat(32) }, 'starts with goose1'], [{ what: 'history', addr: A, kind: 'pool' }, 'kind is one of'], [{ what: 'sends', before: '5&x=1' }, 'whole number'], [{ what: 'sends', before: -1 }, 'whole number'], [{ what: 'block', height: 1.5 }, 'whole number']])
    check((await read(a, {})).includes?.(says), `refused: ${JSON.stringify(a)}`);
  check(asked.length === 0, 'and nothing was asked');
  // no such server, down, not ready
  check(same(await read({ what: 'top' }, { error: 'not_found' }, 404), { off: true }) && (await read({ what: 'block', height: 9 }, null, 404)) === 'error: the explorer server has no such block', 'a node that keeps no index reads off');
  for (const [status, error, says] of [[503, 'not_ready', 'still reading the chain'], [503, 'explorer_stopped', 'its own check of the numbers failed'], [400, 'bad_request', 'this page of the list is too old: open its first page'], [429, '<b>', 'busy'], [502, undefined, 'busy']]) check((await read({ what: 'top' }, error && { error }, status)).includes(says), `${status} ${error}`);
  // one wrong value and the whole answer is refused; what nobody asked for is left behind
  const first = (o) => Object.values(o).find(Array.isArray)?.[0] || o;
  for (const [k, o] of Object.entries(REAL)) for (const f of Object.keys(first(o)).filter((f) => f !== 'ok')) for (const evil of ['<img src=x>', -1, null, undefined, {}]) {
    if (evil === null && ['name', 'first', 'last', 'first_from'].includes(f)) continue;
    if (evil === undefined && (k.startsWith('history') || k.startsWith('days'))) continue;
    const bent = structuredClone(o); if (evil === undefined) delete first(bent)[f]; else first(bent)[f] = evil;
    const v = await read({ what: k.split('-')[0], ...q[k] }, bent); if (!/does not read/.test(v)) check(false, `${k}.${f} = ${JSON.stringify(evil)} came through`);
  }
  for (const addr of [' ' + A, A + '\n', A.toUpperCase(), '02'.repeat(32)]) check(/does not read/.test(await read({ what: 'top' }, { ...REAL.top, top: [{ ...REAL.top.top[0], addr }] })), 'an address in another form: ' + JSON.stringify(addr));
  check(!JSON.stringify(await read({ what: 'overview' }, { ...REAL.overview, html: '<b>' })).includes('<'), 'an unknown field is left behind');
  for (const o of [null, {}, { ...REAL.top, top: 5 }, { ...REAL.top, top: Array(1025).fill(REAL.top.top[0]) }]) check(/does not read/.test(await read({ what: 'top' }, o)), 'no list, or too long a one');
  check(/does not read/.test(await read({ what: 'address', addr: REAL['address-receiver'].addr }, REAL.address)) && /does not read/.test(await read({ what: 'block', height: 5 }, REAL['block-split'])), 'an answer about something else');
  for (const ok of [undefined, false, 'true'])
    check(/does not read/.test(await read({ what: 'top' }, { ...REAL.top, ok })), 'HTTP 200 needs true: ' + ok);
  for (const what of ['sends', 'waiting', 'top', 'days']) {
    const { height, ...reply } = REAL[what];
    check(/does not read/.test(await read({ what }, reply)), what + ' requires its own height');
  }
  const days = { what: 'days', addr: A };
  for (const addr of [undefined, REAL['address-receiver'].addr])
    check(/does not read/.test(await read(days, { ...REAL['days-address'], addr })), 'address days must name the requested address');
  check((await read({ what: 'days' }, REAL.days)).days.length === REAL.days.days.length, 'global days need no address');
  check((await read({ what: 'top' }, { error: 'bad_request' }, 503)).includes('busy'), 'a 503 is not an expired cursor');
  // the desktop has the same table
  const rust = readFileSync(join(ROOT, 'node', 'crates', 'goose-wallet-app', 'src', 'explorer.rs'), 'utf8');
  for (const c of R.EXPLORER_CALLS) check(rust.includes(`"${c.join('|')}"`), 'explorer.rs has the line of ' + c[0]);
}

// ---- the second node (node.js): what each of two made-up nodes, A and B, is asked and in which order, the answer or the error, and
// the node in use afterwards. Only build.py writes net.js, so a copy of node.js in a temporary folder reads a made-up one, and each
// load() is a page loaded again. Nothing reaches a network and nothing waits: a slow node throws what a timeout throws.
{
  const dir = mkdtempSync(join(tmpdir(), 'goose-node-')), realFetch = globalThis.fetch;
  const A = 'http://a.test', B = 'http://b.test', CHAIN = 'aa'.repeat(32), PATH = '/api/account?addr=' + hexA;
  const source = readFileSync(join(HERE, '..', 'src', 'node.js'), 'utf8').replace(/'\.\/(core|reads)\.js'/g, (_, f) => JSON.stringify(new URL(`../src/${f}.js`, import.meta.url).href));
  let loads = 0, asked = [], nodes = {};
  const load = (backup) => {
    const n = ++loads, file = join(dir, `node${n}.mjs`);
    writeFileSync(join(dir, `net${n}.mjs`), `export default ${JSON.stringify({ net: 'test', chainId: CHAIN, genesisTime: 0, node: A, backup })};\n`);
    writeFileSync(file, source.replace("'./net.js'", `'./net${n}.mjs'`));
    return import(pathToFileURL(file).href);
  };
  // a node: one function for every question, or one for each call. up(h) is a good one at height h: its address holds h GOOSE and
  // 288 more in the vault, of which h / 10 have dripped, so a mix of two nodes' answers shows
  const json = (o, status = 200) => () => new Response(JSON.stringify(o), { status }), throwing = (e) => () => { throw e; };
  const up = (h, more) => ({ status: json({ chain_id: CHAIN, height: `${h}`, time: '100', rules: { VAULT_DRIP_BLOCKS: '2880' } }), block: json({ h }), history: json({ heights: [] }),
    account: json({ balance: `${h}00000000`, nonce: '3', held: [{ gross: '28800000000', release: '1' }], vesting: [] }), ...more });
  const cut = (e) => () => { let n = 0; return new Response(new ReadableStream({ pull(c) { if (n++) c.error(e); else c.enqueue(new TextEncoder().encode('{"chain_')); } })); };
  const gone = throwing(new TypeError('fetch failed')), late = new DOMException('timed out', 'TimeoutError'), slow = throwing(late), stray = up(10, { status: json({ chain_id: 'bb'.repeat(32), height: '10' }) });
  const SILENT = 'the node did not answer', OTHER = "this node is on another chain: its CHAIN_ID is not this wallet's", refused = (w) => 'the node refused: ' + w;
  const gatewayWords = { 502: 'bad_gateway', 503: 'not_ready', 504: 'gateway_timeout' };
  const noAnswer = { silent: gone, slow, 'cut off': cut(new TypeError('terminated')), 'slow half way': cut(late),
    ...Object.fromEntries(Object.entries(gatewayWords).map(([st, error]) => [st, json({ error }, +st)])) };
  const answers = [['429', json({ error: 'busy' }, 429), 'busy'], ['500', json({ error: 'internal_error' }, 500), 'internal_error'], ['404', json({ error: 'not_found' }, 404), 'not_found'], ['not JSON', () => new Response('not-json'), '?'],
    ['too long', () => new Response('x'.repeat((2 << 20) + 1)), '?'], ['too long, as it says', () => new Response('{}', { headers: { 'content-length': `${(2 << 20) + 1}` } }), '?']];
  const height = async (m, at) => (await m.status(at)).height, balance = async (m, at) => +(await m.get(PATH, at)).balance / 1e8, account = async (m, at) => m.show((await m.account(new Uint8Array(32), at)).balance);
  const address = async (m) => { const r = await m.explorer.address({ addr: me }); return [r.height, r.balance_goose, r.locked_goose, r.history]; };
  // one read, with A and B as they are now
  const step = async (what, m, a, b, read, requests, says, use = 'A') => {
    asked = []; nodes = { [A]: a, [B]: b };
    const got = [await read(m).catch((e) => e.message), asked.join(), m.inUse()];
    check(same(got, [says, requests, { A, B }[use]]), `second node, ${what}: ${JSON.stringify(got)}`);
  };
  globalThis.fetch = async (url) => {
    const { origin, pathname, search } = new URL(url), call = pathname.slice(5), node = nodes[origin];
    asked.push(({ [A]: 'A ', [B]: 'B ' })[origin] + call + (search === '?addr=' + hexA ? '' : search));
    return (typeof node === 'function' ? node : node[call])();
  };
  try {
    // no answer: the other node is checked and asked, and reading stays there until that one gives none
    for (const [k, a] of Object.entries(noAnswer)) {
      let m = await load(B);
      await step(`the first ${k}`, m, a, up(20), height, 'A status,B status', 20, 'B');
      await step(`the first ${k}, then back`, m, up(10), up(21), height, 'B status', 21, 'B');
      await step(`the second ${k}`, m, up(11), a, balance, 'B account,A status,A account', 11);
      await step(`the first ${k} again`, m, up(11, { account: a }), up(22), balance, 'A account,B status,B account', 22, 'B');
      m = await load(B);
      await step(`both ${k}`, m, a, a, height, 'A status,B status', SILENT);
      await step(`the second ${k} after its check`, m, a, up(20, { account: a }), balance, 'A status,B status,B account', SILENT);
    }
    // an answer: reading stays, whatever it says
    for (const [k, a, w] of answers) {
      let m = await load(B);
      await step(`${k} at first`, m, a, up(20), height, 'A status', refused(w));
      await step(`${k} before, good now`, m, up(10), up(20), balance, 'A status,A account', 10);
      await step(`${k} later`, m, up(10, { account: a }), up(20), balance, 'A account', refused(w));
      m = await load(B);
      await step(`${k} from the second`, m, gone, up(20, { account: a }), balance, 'A status,B status,B account', refused(w), 'B');
      await step(`${k} for the second's check`, await load(B), gone, up(20, { status: a }), balance, 'A status,B status', SILENT);
    }
    // another chain: try the other node and check its chain before using its answers
    await step('the first status on another chain', await load(B), stray, up(20), height, 'A status,B status', 20, 'B');
    await step('the first check on another chain', await load(B), stray, up(20), balance, 'A status,B status,B account', 20, 'B');
    let m = await load(B);
    await step('two reads, one check per node', m, stray, up(20), (x) => Promise.all([balance(x), balance(x)]), 'A status,B status,B account,B account', [20, 20], 'B');
    await step('the first back on this chain', m, up(10), stray, height, 'B status,A status', 10);
    await step('the first leaves this chain', m, stray, up(20), height, 'A status,B status', 20, 'B');
    await step('held on the first after it leaves', m, stray, up(20), (x) => height(x, A), 'A status', OTHER, 'B');
    m = await load(B);
    await step('both on another chain', m, stray, stray, balance, 'A status,B status', OTHER);
    await step('the first on another chain, the second silent', m, stray, gone, height, 'A status,B status', OTHER);
    for (const read of [height, balance]) await step('the second on another chain', m, gone, stray, read, 'A status,B status', SILENT);
    await step('the second back on this chain', m, gone, up(20), balance, 'A status,B status,B account', 20, 'B');
    // no second address: one node, no check before a read, and a cut-off body reads as it always did
    for (const none of [undefined, '']) {
      m = await load(none);
      for (const [k, a] of Object.entries(noAnswer)) await step(`no second address, ${k}`, m, a, up(20), height, 'A status', a === gone || a === slow ? SILENT : refused(gatewayWords[k] ?? '?'));
      await step('no second address, another chain', m, stray, up(20), height, 'A status', OTHER);
      await step('no second address, a read', m, stray, up(20), balance, 'A account', 10);
      await step('no second address, an old node', m, up(10, { history: gone }), up(20), address, 'A status,A account,A history,A status,A history', [10, '10', '287', false]);
      await step('no second address, held', m, up(10), up(20), () => m.hold(), 'A status', A);
    }
    // two reads at once share one check of each node
    const both = (read) => (x) => Promise.all([read(x, 1), read(x, 2)]), block = async (x, n) => (await x.get('/api/block?height=' + n)).h;
    await step('two at once', await load(B), up(10, { block: gone }), up(20), both(block), 'A status,A block?height=1,A block?height=2,B status,B block?height=1,B block?height=2', [20, 20], 'B');
    await step('two status at once', await load(B), gone, up(20), both((x) => height(x)), 'A status,B status', [20, 20], 'B');
    // two old reads of A fail late: one when reading has moved to B, one when it is back at A. Neither moves it
    m = await load(B);
    await step('before the late ones', m, up(10), up(20), height, 'A status', 10);
    const fails = [];
    nodes[A] = () => new Promise((_, no) => { fails.push(() => no(new TypeError('late'))); });
    const old = [height(m), height(m)], fail = (i) => () => { fails[i](); return old[i]; };
    await step('moved meanwhile', m, gone, up(20), height, 'A status,B status', 20, 'B');
    await step('late, reading at B', m, up(10), up(21), fail(0), 'B status', 21, 'B');
    await step('moved back', m, up(11), gone, height, 'B status,A status', 11);
    await step('late, reading back at A', m, up(11), up(22), fail(1), 'B status', 22);
    // one node held: asked alone, and it never moves reading; other reads move without it
    await step('held with a 503', await load(B), json({ error: 'busy' }, 503), up(20), (x) => height(x, A), 'A status', SILENT);
    m = await load(B);
    await step('hold, both silent', m, gone, gone, () => m.hold(), 'A status,B status', SILENT);
    await step('hold', m, gone, up(20), () => m.hold(), 'A status,B status', B, 'B');
    for (const [read, call, checked, says] of [[height, 'status', 'B status', 20], [balance, 'account', 'B status,B account', 20], [account, 'account', 'B status,B account', '20']]) {
      const held = (x) => read(x, B);
      await step(`held, ${read.name}`, m, up(10), up(20), held, 'B ' + call, says, 'B');
      await step(`held and silent, ${read.name}`, m, up(10), up(20, { [call]: gone }), held, 'B ' + call, SILENT, 'B');
      await step(`held and checked again, ${read.name}`, m, up(10), up(20), held, checked, says, 'B');
      await step(`held, not in use, ${read.name}`, await load(B), up(10), up(20), held, checked, says);
      await step(`held on another chain, ${read.name}`, await load(B), up(10), stray, held, 'B status', OTHER);
    }
    // An old node's hidden /api/history refusal alone keeps the current node.
    await step('an old node', await load(B), up(10, { history: gone }), up(20), address, 'A status,A account,A history,A status,A history', [10, '10', '287', false]);
    await step('a slow history', await load(B), up(10, { history: slow }), up(20), address, 'A status,A account,A history,B status,B history', [10, '10', '287', true], 'B');
    await step('a 502 on history', await load(B), up(10, { history: noAnswer[502] }), up(20), address, 'A status,A account,A history,B status,B history', [10, '10', '287', true], 'B');
    let left = 1;
    await step('gone at its history', await load(B), up(10, { status: () => (left-- > 0 ? up(10).status() : gone()), history: gone }), up(20), address, 'A status,A account,A history,A status,B status,B history', [10, '10', '287', true], 'B');
    // reading moves between the height and the account: both are asked again, so that all of it is one node's
    await step('moved at the account', await load(B), up(10, { account: gone }), up(20), address, 'A status,A account,B status,B account,B status,B account,B history', [20, '20', '286', true], 'B');
    // the same when other reads move it, one for each [A, B] of moves, while A's answer to one call is still on its way
    const during = (call, then, ...moves) => up(10, { [call]: async () => { for (const [a, b] of moves) { nodes = { [A]: a, [B]: b }; await height(m); } return then(); } });
    m = await load(B);
    await step('moved while the account waits', m, during('account', up(10).account, [gone, up(20)]), up(20), address, 'A status,A account,A status,B status,B status,B account,B history', [20, '20', '286', true], 'B');
    m = await load(B);
    await step('before the height waits', m, up(10), up(20), height, 'A status', 10);
    await step('moved while the height waits', m, during('status', up(10).status, [gone, up(20)]), up(20), address, 'A status,A status,B status,B account,B status,B account,B history', [20, '20', '286', true], 'B');
    m = await load(B);
    await step('moved and back while the account waits, then B answers it', m, during('account', () => { nodes[B] = up(20); return gone(); }, [gone, up(20)], [up(10), gone]), up(20), address,
      'A status,A account,A status,B status,B status,A status,B status,B account,A status,A account,A history', [10, '10', '287', true]);
  } finally { globalThis.fetch = realFetch; rmSync(dir, { recursive: true, force: true }); }
}

console.log(`web wallet reads: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
