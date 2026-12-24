// The web wallet's list of sends (src/goose-web.js, the page's own code) against a small made-up node: one line per
// send, and the next number behind a node that fell back (old lines and settled sends aside). The page's clock, timers and storage are stand-ins; nothing leaves this process.
//
//   sh web/tests/run.sh
import { register } from 'node:module';
import { argon2id } from '@noble/hashes/argon2.js';
import * as W from '../src/wallet-core.js';

const NET = { net: 'goosecoin-3-test', chainId: '11'.repeat(32), node: 'http://node.test', minFee: '1000', genesisTime: 1700000000, version: '0.0.0' };
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };

// ---- the node: `takes` is whether it keeps the sends it is given, `blocks` the height each mined send is at. Like a real
// one it quotes from the balance alone. `asked` is every path the page asked for
const SIG = 2420;
const node = { height: 120, nonce: 5, balance: 5000000000n, takes: true, waiting: new Set(), blocks: new Map() };
const asked = [];
let meanwhile = null;   // something another tab does while the node answers a quote's question
function answer(url, opts) {
  const u = new URL(url);
  asked.push(`${opts.method || 'GET'} ${u.pathname}`);
  if (opts.method === 'POST') {
    const tx = W.unhex(JSON.parse(opts.body).tx);
    const id = W.hex(W.taggedHash(NET.net, 'txid', tx.subarray(0, tx.length - SIG)));
    if (node.takes && !(node.strict && !node.strict(id))) node.waiting.add(id);
    return {};
  }
  if (u.pathname === '/api/status') return { height: String(node.height), time: '1800000000', chain_id: NET.chainId };
  if (u.pathname === '/api/account') {
    if (meanwhile) meanwhile();
    return { balance: String(node.balance), nonce: String(node.nonce) };
  }
  if (u.pathname === '/api/quote') {
    const amt = BigInt(u.searchParams.get('amount')), fee = BigInt(u.searchParams.get('fee'));
    const code = amt < 1n ? 'E_TX_AMOUNT' : fee < BigInt(NET.minFee) ? 'E_TX_FEE' : amt + fee > node.balance ? 'E_TX_FUNDS' : null;
    return code ? { enough: false, code } : { enough: true };
  }
  if (node.down) throw new Error('no answer');
  if (u.pathname !== '/api/tx') throw new Error(`the test's node has no ${u.pathname}`);
  const id = u.searchParams.get('id');
  if (node.blocks.has(id)) return { status: 'mined', height: String(node.blocks.get(id)) };
  return { status: node.waiting.has(id) ? 'waiting' : 'unknown' };
}
function mine(id) { node.waiting.delete(id); node.height++; node.nonce++; node.blocks.set(id, node.height); }

// ---- the page's surroundings
const kept = new Map(), timers = [];
const put = (name, value) => Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
put('window', globalThis); put('self', globalThis); put('top', globalThis);
put('document', { documentElement: { classList: { add() {} } } });
let turn = Promise.resolve();   // Web Locks: one holder at a time (the page sends nothing without them)
put('navigator', { locks: { request: (name, fn) => { const p = turn.then(fn); turn = p.catch(() => {}); return p; } } });
put('addEventListener', () => {});
put('localStorage', { getItem: (k) => kept.get(k) ?? null, setItem: (k, v) => { kept.set(k, String(v)); } });
put('fetch', async (url, opts) => new Response(JSON.stringify(answer(url, opts))));
put('Worker', class {
  postMessage({ pw, salt, m, t, p }) { queueMicrotask(() => this.onmessage({ data: { key: argon2id(pw, salt, { m, t, p, dkLen: 32 }) } })); }
  terminate() {}
});
const realTimeout = globalThis.setTimeout, realNow = Date.now;
let ahead = 0;
Date.now = () => realNow() + ahead;
put('setTimeout', (fn) => realTimeout(fn, 0));   // a send's waits between its looks at the node
put('setInterval', (fn, ms) => { timers.push({ fn, ms }); return 0; });

// the page gets its net.js from the build: here it is NET
const module = (code) => 'data:text/javascript,' + encodeURIComponent(code);
register(module(`export const resolve = (s, c, next) => (s === './net.js'
  ? { url: ${JSON.stringify(module(`export default ${JSON.stringify(NET)};`))}, shortCircuit: true } : next(s, c));`));
await import('../src/goose-web.js');
const G = window.goose, tick = timers.find((t) => t.ms === 15000).fn;
const landed = [], refused = [];
G.on('landed', (e) => landed.push(e.id));
G.on('refused', (e) => refused.push(e.id));
const lines = async (id) => (await G.call('wallet.activity')).items.filter((x) => x.id === id).map((x) => x.status);
const times = (list, id) => list.filter((x) => x === id).length;

const PASSWORD = 'a long password 1';
const me = W.keysFromSecret(new Uint8Array(32).fill(7)), to = W.keysFromSecret(new Uint8Array(32).fill(8));
kept.set(`goose-web/${NET.net}/keyfile`, W.sealKeyfile(me, NET.net, PASSWORD));
await G.call('wallet.unlock', { password: PASSWORD });
for (const t0 = realNow(); !kept.has(`goose-web/${NET.net}/sends`);) {   // unlock's own look at the node is over
  if (realNow() - t0 > 20000) { console.error('FAIL the first look at the node never saved the list'); process.exit(1); }
  await new Promise((r) => realTimeout(r, 1));
}
const idWith = (goose, nonce) => W.buildSend({ netId: NET.net, chainId: W.unhex(NET.chainId) }, me, to.addr, goose * 100000000n, 1000n, nonce).txid;
const send = (goose) => G.call('wallet.send', { to: to.address, amount: String(goose) });

// ---- a send the node never took is refused; the same send made again is the same send: one line, landed once
node.takes = false;
const first = (await send(1n)).id;
check(first === idWith(1n, 5n), 'the first send takes the account\'s number');
ahead += 11 * 60000;
await tick();   // offered again
await tick();
check((await lines(first)).join() === 'refused (not_taken)', 'a send the node never showed is refused');
node.takes = true;
check((await send(1n)).id === first, 'the same amount to the same address with the same number is the same send');
check((await lines(first)).join() === 'on its way', `sent again: one line, on its way (got: ${await lines(first)})`);
mine(first);
await tick();
check((await lines(first)).join() === 'in block 121', `mined: one line, in its block (got: ${await lines(first)})`);
check(times(refused, first) === 1 && times(landed, first) === 1, `refused once, landed once (got: ${times(refused, first)}, ${times(landed, first)})`);

// ---- the node falls back behind a landed send: a new send takes the next number, not the one already used
const now = { ...node, waiting: new Set(node.waiting), blocks: new Map(node.blocks) };
Object.assign(node, { height: 110, nonce: 5, blocks: new Map() });
const second = (await send(2n)).id;
check(second === idWith(2n, 6n), `behind a landed send: the next number${second === idWith(2n, 5n) ? ' (got: the used one)' : ''}`);
Object.assign(node, now, { waiting: node.waiting });
mine(second);
await tick();
check((await lines(first)).join() === 'in block 121' && (await lines(second)).join() === 'in block 122', 'both sends are in their blocks');

// ---- landed sends the account has passed do not hold a number back
const third = (await send(2n)).id;
check(third === idWith(2n, 7n), 'the node is level again: the account\'s own number');

// ---- a landed send 2,880 blocks down is settled: it does not hold a number back
mine(third);
await tick();
check((await lines(third)).join() === 'in block 123', `the third send is in its block (got: ${await lines(third)})`);
Object.assign(node, { height: 123 + 2880, nonce: 7 });
await tick();
const fourth = (await send(5n)).id;
check(fourth === idWith(5n, 7n), "a landed send 2,880 blocks down: the account's own number");
mine(fourth);
await tick();

// ---- the block of a send 12 blocks down leaves the chain and the node has lost the send: a new send waits behind it,
// and both reach the node at the next looks (this node takes a send only when the number before it is there)
{
  const fifth = (await send(7n)).id;
  mine(fifth);
  await tick();
  node.height += 12;
  ahead += 31 * 60000;
  await tick();   // 10 or more blocks down: looked at now, and then not for half an hour
  node.blocks.delete(fifth);
  node.nonce--;
  node.strict = (id) => id === fifth || node.waiting.has(fifth);
  const sixth = (await send(8n)).id;
  node.down = true;   // one look that gets no answer does not bring the half hour back
  await tick();
  node.down = false;
  check(sixth === idWith(8n, 9n), 'behind a send whose block left the chain: the next number');
  for (let i = 0; i < 4; i++) { ahead += 61000; await tick(); }
  check(node.waiting.has(fifth) && node.waiting.has(sixth), 'both sends are at the node within a few minutes');
  delete node.strict;
  mine(fifth); mine(sixth);
  await tick();
}

// ---- the quote and "You can spend" count the sends on their way, once each, and ask the node nothing more for it
const FUNDS = 'not enough GOOSE for the amount and the fee', SENDS_KEPT = `goose-web/${NET.net}/sends`;
const quote = (goose, fee) => G.call('wallet.quote', { to: to.address, amount: goose, fee });
const says = async (goose, want, what) => {
  const q = await quote(goose);
  check(q.enough === want && q.why === (want ? null : FUNDS), `${what}: ${goose} is ${want ? '' : 'not '}enough (got: ${q.enough}, ${q.why})`);
};
const spendable = async (want, what) => {
  const b = await G.call('wallet.balance');
  check(b.spendable_goose === want, `${what}: ${want} can be spent (got: ${b.spendable_goose} of ${b.balance_goose})`);
};
const asks = async (fn) => { const from = asked.length; await fn(); return asked.slice(from); };
{
  const before = { ...node, waiting: new Set(node.waiting), blocks: new Map(node.blocks) }, listBefore = kept.get(SENDS_KEPT);
  kept.set(SENDS_KEPT, '[]');
  const first = BigInt(node.nonce);
  node.balance = 1000000000n;
  await spendable('10', 'nothing on its way');
  const plain = await asks(() => says('9.99999', true, 'nothing on its way'));
  const six = (await send(6n)).id;
  await spendable('3.99999', '6 on its way');
  await says('5', false, '6 on its way');
  await says('3.99998001', false, '6 on its way, one unit too many');
  const counted = await asks(() => says('3.99998', true, '6 on its way, all that is left'));
  check(counted.length === plain.length, `a quote that counts sends asks the node no more often (got: ${plain} and ${counted})`);
  check((await quote('0')).why === 'the amount must be more than zero', '6 on its way: a quote for nothing says so');
  check((await quote('1', '0.00000001')).why === 'the fee is below the smallest fee', '6 on its way: a fee that is too low says so');
  let said = '';
  const tried = await asks(() => send(5n).catch((e) => { said = e.message; }));
  check(said === FUNDS && !tried.includes('POST /api/tx'), `a send of 5 stops here, not at the node (got: ${said || 'it went out'})`);
  // lines from before the sender was written down: the signed bytes say it
  const withFrom = kept.get(SENDS_KEPT);
  kept.set(SENDS_KEPT, JSON.stringify(JSON.parse(withFrom).map(({ from, ...x }) => x)));
  await says('5', false, "an old line of this wallet's");
  kept.set(SENDS_KEPT, withFrom);
  const one = await send(1n).then((v) => v.id, (e) => e.message);
  check(one === idWith(1n, first + 1n), `a send of 1 behind it goes out (got: ${one})`);
  await spendable('2.99998', '6 and 1 on their way');
  // both landed and the balance has paid for them, and the page has not looked yet
  mine(six);
  mine(one);
  node.balance = 299998000n;
  await spendable('2.99998', 'both landed, not looked at yet');
  await says('2.99997', true, 'both landed, not looked at yet');
  await tick();
  check((await lines(six)).join().startsWith('in block') && (await lines(one)).join().startsWith('in block'), 'both are in their blocks');
  await says('2.99997', true, 'both landed');
  // the node falls back behind them: the balance and the number from before
  Object.assign(node, { nonce: Number(first), balance: 1000000000n });
  await spendable('2.99998', 'the node is behind both');
  await says('5', false, 'the node is behind both');
  // another tab makes a send between this one's quote and its turn
  kept.set(SENDS_KEPT, '[]');
  const theirs = W.buildSend({ netId: NET.net, chainId: W.unhex(NET.chainId) }, me, to.addr, 600000000n, 1000n, first);
  meanwhile = () => {
    meanwhile = null;
    kept.set(SENDS_KEPT, JSON.stringify([{ id: theirs.txid, from: me.address, raw: theirs.tx, nonce: String(first), amount: '600000000', fee: '1000',
      other: to.address, time: Math.floor(Date.now() / 1000), status: 'on its way', height: null, seen: true }]));
  };
  said = '';
  await send(5n).catch((e) => { said = e.message; });
  check(said === FUNDS, `behind another tab's send of 6 a send of 5 stops here (got: ${said || 'it went out'})`);
  Object.assign(node, before);
  kept.set(SENDS_KEPT, listBefore);
}

// ---- another wallet in the same browser: what the first one sent does not number its sends, and is never
// refused by its number
{
  const KEYFILE = `goose-web/${NET.net}/keyfile`, SENDS = `goose-web/${NET.net}/sends`;
  // another wallet's lines are not in this one's Activity: here the list as the browser keeps it is read
  const lines = async (id) => JSON.parse(kept.get(SENDS)).filter((x) => x.id === id).map((x) => x.status);
  const b = W.keysFromSecret(new Uint8Array(32).fill(10)), saved = kept.get(KEYFILE);
  const bId = (goose, nonce) => W.buildSend({ netId: NET.net, chainId: W.unhex(NET.chainId) }, b, to.addr, goose * 100000000n, 1000n, nonce).txid;
  const use = async (file, nonce) => {
    await G.call('wallet.lock');
    kept.set(KEYFILE, file);
    node.nonce = nonce;
    await G.call('wallet.unlock', { password: PASSWORD });
  };
  const until = async (id, status) => {   // a tick of the page's own may be on its way: look until it is done
    for (let i = 0; i < 200 && (await lines(id)).join() !== status; i++) { await tick(); await new Promise((r) => realTimeout(r, 1)); }
    check((await lines(id)).join() === status, `the send is ${status} (got: ${await lines(id)})`);
  };
  const last = (await send(6n)).id;   // number 10, on its way; number 9 is in a block
  await use(W.sealKeyfile(b, NET.net, PASSWORD), 1);   // not 0: a first send also carries the key, which this node does not read
  // of the 50, the 6 on their way are the other wallet's; without its sender written down the signed bytes still say so
  await spendable('50', "another wallet's send on its way");
  await says('49.99999', true, "another wallet's send on its way");
  const list = kept.get(SENDS);
  kept.set(SENDS, JSON.stringify(JSON.parse(list).map(({ from, ...x }) => x)));
  await spendable('50', "an old line of another wallet's");
  await says('49.99999', true, "an old line of another wallet's");
  kept.set(SENDS, list);
  const own = (await send(1n)).id;
  check(own === bId(1n, 1n), "behind another wallet's sends: the account's own number");
  // this wallet's number is past the other one's send, and the node does not have that send: no reason to refuse it
  node.waiting.delete(last);
  node.waiting.delete(own);
  node.blocks.set(own, node.height);
  node.nonce = 20;
  await until(own, `in block ${node.height}`);
  check((await lines(last)).join() === 'on its way', `another wallet's send is left as it is (got: ${await lines(last)})`);
  node.nonce = 2;
  check((await send(2n)).id === bId(2n, 2n), "behind another wallet's send on its way: the next number of this one");
  node.blocks.set(last, node.height);
  await until(last, `in block ${node.height}`);   // that is true for any sender
  // lines from before the sender was written down: a landed one does not count, one on its way does
  const strip = () => kept.set(SENDS, JSON.stringify(JSON.parse(kept.get(SENDS)).map(({ from, ...x }) => x)));
  strip();
  check((await send(3n)).id === bId(3n, 3n), 'old lines: a landed send does not count, the sends on their way do');
  strip();
  node.blocks.delete(last);
  node.waiting.add(last);
  await until(last, 'on its way');
  check((await send(4n)).id === bId(4n, 4n), 'old lines: a send on its way holds its own number (10), and the next send takes the lowest free one');
  await use(saved, 10);
}

// ---- a node that kept a send and never showed it: the next send would be a second one, so the person is asked first, once
{
  kept.set(SENDS_KEPT, '[]');
  const n = BigInt(node.nonce), pay = { to: to.address, amount: '1' };
  const fails = (a) => G.call('wallet.send', a).then(() => false, (e) => /may have arrived after all/.test(e.message));
  node.balance = 1000000000n;
  node.takes = false;
  const lost = (await send(1n)).id;
  ahead += 11 * 60000;
  await tick();   // offered again
  await tick();
  node.takes = true;
  check((await lines(lost)).join() === 'refused (not_taken)' && (await quote('1')).maybe_paid === null, 'refused, its number still free: nothing is asked');
  node.nonce++;
  check(typeof (await quote('1')).maybe_paid === 'string' && await fails(pay), 'refused, its number used since: the person is asked first');
  check((await G.call('wallet.send', { ...pay, again_ok: true })).id === idWith(1n, n + 1n), 'and it is sent once they say so');
  check((await quote('1')).maybe_paid === null, 'asked once');
}

console.log(`web wallet sends: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
