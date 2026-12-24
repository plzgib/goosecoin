// The web wallet's sends, locks and Activity against a node that can be wrong, in plain Node: the real goose-web.js (and,
// for some cases, the real screens of ui/app.js) with stand-ins for the browser, the FakeNode behind fetch, and a clock
// the test moves. Each tab is its own copy of the page; all of them share the storage, the Web Locks and the node.
//
//   sh web/tests/run.sh          or, against another copy of the source:  node web/tests/test_safer_sends.mjs ROOT
import { AsyncLocalStorage } from 'node:async_hooks';
import { cpSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import vm from 'node:vm';
import * as W from '../src/wallet-core.js';
import { FakeNode } from './fake-node.mjs';

const WEB = join(dirname(fileURLToPath(import.meta.url)), '..');
const ROOT = process.argv[2] || join(WEB, '..');
const SRC = join(ROOT, 'web', 'src'), UI = join(ROOT, 'node', 'crates', 'goose-wallet-app', 'ui');
const NET = 'goosecoin-3-test', CHAIN = '11'.repeat(32), PW = 'correct horse battery', COIN = 100000000n, MIN = 60000;
const KEY = (k) => `goose-web/${NET}/${k}`;

let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };

// ------------------------------------------------------------------ the browser, as far as goose-web.js uses it
const real = { setTimeout, now: Date.now };
let now = 1800000000000;
Date.now = () => now;
globalThis.setTimeout = (fn, ms, ...a) => real.setTimeout(fn, 0, ...a);   // the page's waits pass at once
const settle = () => new Promise((r) => real.setTimeout(r, 25));   // lets everything already started finish

const here = new AsyncLocalStorage();   // which tab the running code belongs to
let tabs = [], data = new Map(), tails = new Map();
let node, route = () => node;   // which node answers a request
let dropped = () => false;      // requests that never arrive
let argon = 0, noMemory = false, whileArgon = () => {};   // whileArgon: something that happens while a key file opens

const fire = (t, ev, e = {}) => here.run(t, () => (t.on[ev] || []).forEach((fn) => fn(e)));
globalThis.document = { documentElement: { classList: { add() {} } } };
Object.defineProperty(globalThis, 'window', { get: () => here.getStore().window });
globalThis.addEventListener = (ev, fn) => { const t = here.getStore(); (t.on[ev] = t.on[ev] || []).push(fn); };
globalThis.setInterval = (fn, ms) => { here.getStore().timers[ms] = fn; return 0; };
globalThis.localStorage = {
  getItem: (k) => data.get(k) ?? null,
  setItem: (k, v) => { data.set(k, String(v)); for (const t of tabs) if (t !== here.getStore()) fire(t, 'storage', { key: k }); },
};
const locks = { request: (name, fn) => { const p = (tails.get(name) || Promise.resolve()).then(() => fn({})); tails.set(name, p.catch(() => {})); return p; } };
Object.defineProperty(globalThis, 'navigator', { value: { locks } });
// Argon2id's stand-in: quick, the same key for the same question, and it counts how often it is asked
globalThis.Worker = class {
  postMessage(d) {
    argon++; whileArgon();
    const key = W.taggedHash(NET, 'test-kdf', W.concat(d.pw, d.salt, Uint8Array.of(d.t, d.p), new TextEncoder().encode(String(d.m))));
    queueMicrotask(() => this.onmessage({ data: noMemory ? {} : { key } }));
  }
  terminate() {}
};
globalThis.fetch = async (url, o = {}) => {
  if (dropped(String(url), o)) throw new TypeError('fetch failed');
  const v = route(String(url), o).answer(String(url), o.body);
  return new Response(o.mode === 'no-cors' ? '' : JSON.stringify(v || { error: 'not_found' }), { status: v ? 200 : 404 });
};

const stage = mkdtempSync(join(tmpdir(), 'goose-web-sends-'));
writeFileSync(join(stage, 'package.json'), '{"type":"module"}\n');
for (const f of ['goose-web.js', 'wallet-core.js', 'reads.js']) cpSync(join(SRC, f), join(stage, f));
writeFileSync(join(stage, 'net.js'), `export default ${JSON.stringify({ net: NET, chainId: CHAIN, node: 'https://node.example', minFee: '1000000', genesisTime: 1700000000, version: 'test' })};\n`);
symlinkSync(join(WEB, 'vendor'), join(stage, 'node_modules'), 'junction');

// One more tab of the wallet. call() answers the command's answer, or { error, code } when it is refused.
async function tab() {
  const t = { on: {}, timers: {}, window: {}, events: [] };
  t.window.top = t.window.self = t.window;
  tabs.push(t);
  await here.run(t, () => import(`${pathToFileURL(join(stage, 'goose-web.js')).href}?tab=${Math.random()}`));
  const G = t.window.goose;
  for (const ev of ['locked', 'refused', 'landed']) G.on(ev, (e) => t.events.push({ ev, ...e }));
  t.call = (name, args = {}) => here.run(t, () => G.call(name, args).catch((e) => ({ error: e.message, code: e.code })));
  t.tick = async () => { await here.run(t, () => t.timers[15000]()); await settle(); };
  t.idleTimer = () => here.run(t, () => t.timers[10000]());
  t.wallet = async () => (await t.call('app.info')).wallet;
  return t;
}
// A new world: one node, one tab with a new wallet that holds 100 GOOSE.
async function start() {
  tabs = []; data = new Map(); tails = new Map(); route = () => node; dropped = () => false; noMemory = false; navigator.locks = locks;
  node = new FakeNode(NET, CHAIN);
  const t = await tab();
  t.address = (await t.call('wallet.create', { password: PW })).address;
  t.me = W.hex(W.decodeAddress(t.address));
  node.account(t.me).balance = 100n * COIN;
  await settle();
  return t;
}
const to = W.keysFromSecret(new Uint8Array(32).fill(9)).address, toHex = W.hex(W.decodeAddress(to));
const got = (n = node) => n.account(toHex).balance / COIN;   // whole GOOSE the other side received
const send = (t, amount = '1') => t.call('wallet.send', { to, amount });
const kept = () => JSON.parse(data.get(KEY('sends'))).map((x) => x.status).join();   // this browser's own list, whatever the blocks show
const statuses = async (t) => (await t.call('wallet.activity')).items.map((x) => x.status).reverse();   // oldest first
const minutes = async (t, n) => { for (let i = 0; i < n; i++) { now += MIN; await t.tick(); } };
const posts = (o) => o.method === 'POST';

try {
  // ---------------------------------------------------------------- sends
  { // the account's number is used and the node does not show the send (its lookup is behind its accounts): the send
    // landed. It is never called refused on that, so nobody is told to send it again.
    const t = await start();
    await send(t);
    node.mine();
    node.blind = true;
    await t.tick();
    check(kept() === 'on its way', `a used number alone is no refusal (${kept()})`);
    check(!t.events.some((e) => e.ev === 'refused'), 'no refused event for a send that landed');
    node.blind = false;
    await t.tick();
    check((await statuses(t))[0] === 'in block 4' && got() === 1n, `it shows in its block once the node shows it (${await statuses(t)})`);
  }
  { // shown by the node, then dropped by it for good: ten minutes after it was last shown it is refused, and the
    // next send takes its number and lands
    const t = await start();
    await send(t, '50');
    await minutes(t, 5);
    node.waiting.clear();
    node.account(t.me).balance = 10n * COIN;   // the node will not take it again
    await minutes(t, 9);
    check((await statuses(t))[0] === 'on its way', 'nine minutes after it was last shown it is still on its way');
    await minutes(t, 3);
    check((await statuses(t))[0] === 'refused (not_taken)', `a send the node dropped is refused ten minutes after it was last shown (${await statuses(t)})`);
    const s = await send(t, '1');
    node.mine();
    await t.tick();
    check(!s.error && node.posts.at(-1).nonce === 0n && got() === 1n, `the next send takes the freed number and lands (${s.error || node.posts.at(-1).nonce})`);
  }
  { // number 0 was refused, number 1 is still on its way: the next send takes 0, the lowest free one, and with that
    // number it cannot land beside the refused send, so nobody is asked
    const t = await start();
    const item = (n, more) => ({ id: `${n}`.repeat(64), from: t.address, nonce: `${n}`, amount: '100000000', fee: '1000000', other: to, time: now / 1000, height: null, ...more });
    data.set(KEY('sends'), JSON.stringify([item(0, { status: 'refused (not_taken)', refusedAt: 3, ask: true }), item(1, { status: 'on its way' })]));
    node.waiting.set('1'.repeat(64), {});
    const s = await send(t);
    check(!s.error && node.posts.at(-1).nonce === 0n, `the next number is the lowest free one (${s.error || node.posts.at(-1).nonce})`);
  }
  { // the same key sent from somewhere else meanwhile (the account is at 5): a send of this page whose number went that
    // way is refused like any other the node does not show, and the next send, asked about, takes the account's number
    const t = await start();
    await send(t);
    node.waiting.clear();
    node.account(t.me).nonce = 5n;
    await minutes(t, 9);
    const nine = kept();
    await minutes(t, 3);
    check(nine === 'on its way' && kept() === 'refused (not_taken)', `a number used elsewhere: refused after ten minutes, not on its way for ever (${nine}, ${kept()})`);
    const asked = await send(t), s = await t.call('wallet.send', { to, amount: '1', again_ok: true });
    check(/may have arrived/.test(asked.error || '') && !s.error && node.posts.at(-1).nonce === 5n, `the next send asks, then takes the account's number (${asked.error || 'sent unasked'}; ${s.error || node.posts.at(-1).nonce})`);
  }
  { // refused, then another send takes its number and is in no block yet: the refused one can still land in its place, so
    // the person is asked before a third send, which would land beside it
    const t = await start();
    const lost = [];
    dropped = (url, o) => posts(o) && lost.push(JSON.parse(o.body).tx) > 0;
    await send(t, '1');
    await minutes(t, 11);
    dropped = () => false;
    check(!(await send(t, '2')).error, 'a send with the refused one\'s own number goes unasked');
    const again = await send(t, '1');
    node.waiting.clear(); node.offer(W.unhex(lost[0])); node.mine();
    await minutes(t, 2); node.mine();
    check(/may have arrived/.test(again.error || '') && got() === 1n, `asked before a send that can land beside a refused one (${again.error || 'sent unasked'}; paid ${got()})`);
  }
  { // the question is about the person who may be paid twice: sends to somebody else neither bring it up nor use it up
    const t = await start();
    dropped = (url, o) => posts(o);
    await send(t, '1');
    await minutes(t, 12);
    dropped = () => false;
    const them = W.keysFromSecret(new Uint8Array(32).fill(7)).address;
    const else1 = await t.call('wallet.send', { to: them, amount: '1' }), else2 = await t.call('wallet.send', { to: them, amount: '2' });
    node.mine(); await t.tick();   // also when a block holds its number: that block can leave the chain
    const again = await send(t, '1');
    check(!else1.error && !else2.error && /may have arrived/.test(again.error || ''), `sends to others go unasked, one to the same person asks (${else1.error || else2.error || again.error || 'sent unasked'})`);
  }
  { // two sends refused, the second made again first: it takes the first one's number, and the second's own bytes can
    // land right behind it, so the person is asked
    const t = await start();
    const lost = [];
    await send(t, '1');
    dropped = (url, o) => posts(o) && lost.push(JSON.parse(o.body).tx) > 0;
    await send(t, '2');
    node.waiting.clear();
    await minutes(t, 12);
    dropped = () => false;
    const again = await send(t, '2');
    node.mine(); node.offer(W.unhex(lost[0])); node.mine();
    check(/may have arrived/.test(again.error || '') && got() === 0n, `asked before a send below a refused one's number (${again.error || 'sent unasked'}; paid ${got()})`);
  }
  { // shown once, then no longer: the next send waits until the node shows it again, or it is refused and its number free
    const t = await start();
    await send(t);
    const raw = node.posts[0].raw;
    node.waiting.clear(); node.blind = true;
    now += 30 * MIN;   // the computer slept: no look since
    const next = await send(t), n = node.posts.filter((p) => p.nonce === 1n).length;
    check(/not shown up/.test(next.error || '') && n === 0, `nothing goes out behind a send the node no longer shows (${next.error || 'sent unasked'}, ${n} signed, ${kept()})`);
    node.blind = false; node.offer(raw);
    await minutes(t, 1);
    const then = await send(t, '2');
    node.mine();
    check(!then.error && got() === 3n, `shown again, the next one goes (${then.error || got()})`);
  }
  { // a refused send that may land keeps its line, and its question, however many sends come after it
    const t = await start();
    const item = (n, more) => ({ id: n.toString(16).padStart(64, '0'), from: t.address, nonce: `${n}`, amount: '100000000', fee: '1000000', time: now / 1000, height: 3, ...more });
    data.set(KEY('sends'), JSON.stringify([item(0, { other: to, status: 'refused (not_taken)', height: null, refusedAt: 3, ask: true }),
      ...Array.from({ length: 200 }, (_, i) => item(i + 1, { other: t.address, status: 'in block 3' }))]));
    node.account(t.me).nonce = 201n;
    await minutes(t, 1);
    const s = await send(t);
    check(/may have arrived/.test(s.error || ''), `asked about a refused send 200 sends ago (${s.error || 'sent unasked'})`);
  }
  { // at most 16 sends are on their way at once, and a number no account can have reached is not believed
    const t = await start();
    for (let i = 0; i < 16; i++) await send(t);
    const more = await send(t);
    check(/16 sends/.test(more.error || '') && node.posts.length === 16, `the 17th send waits (${more.error || 'sent'})`);
    node.account(t.me).nonce = 2n ** 60n;
    const far = await send(t);
    check(/not believable/.test(far.error || '') && node.posts.length === 16, `nothing is signed with such a number (${far.error || 'sent'})`);
  }
  { // a new send does not go out behind one the node has not shown
    const t = await start();
    dropped = (url, o) => posts(o);
    await send(t);
    dropped = () => false;
    const next = await send(t, '2');
    check(/not shown up/.test(next.error || '') && node.posts.length === 0, `nothing goes out behind a send the node has not shown (${next.error || 'sent'})`);
  }
  { // a lookup that names a block above the node's own tip is not believed: the send stays on its way and lands
    const t = await start();
    const s = await send(t);
    node.mined.set(s.id, 10 ** 12); node.waiting.delete(s.id);
    await t.tick();
    const then = kept();
    node.mined.delete(s.id);
    await minutes(t, 2); node.mine(); await t.tick();
    check(then === 'on its way' && kept() === 'in block 4' && got() === 1n, `a block above the node's tip is not the send's block (${then}, ${kept()}; paid ${got()})`);
  }
  { // in a block that left the chain while the wallet was away for more than 2,880 blocks: one more look finds that out,
    // and the send is offered again. In its block that deep, it is settled: that look was the last
    const t = await start();
    const s = await send(t);
    node.mine(); await t.tick();
    node.mined.delete(s.id); node.blocks.set(4, []);
    Object.assign(node.account(t.me), { balance: 100n * COIN, nonce: 0n }); node.account(toHex).balance = 0n;
    node.height += 3000; now += 1500 * MIN;
    await minutes(t, 3); node.mine(); await t.tick();
    check(kept() === `in block ${node.height}` && got() === 1n, `a send whose block went while the wallet was away is offered again (${kept()}; paid ${got()})`);
    const looks = async () => { node.asked.length = 0; now += 31 * MIN; await t.tick(); return node.asked.filter((p) => p === '/api/tx').length; };
    node.height += 2880;
    check(await looks() === 1 && await looks() === 0, 'a send seen 2,880 blocks down is not asked about again');
  }
  { // a send that never reached the node, and the page was closed for longer than ten minutes: the first look offers it
    // again, and only a later one may call it refused
    const t = await start();
    dropped = (url, o) => posts(o);
    await send(t);
    const u = async () => { tabs = []; const v = await tab(); await v.call('wallet.unlock', { password: PW }); await settle(); return v; };
    now += 60 * MIN;
    const away = await u(), first = kept();
    await away.tick();
    check(first === 'on its way' && kept() === 'refused (not_taken)', `after an hour away: offered first, refused at a later look (${first}, ${kept()})`);
    dropped = () => false;
    await send(away, '2');   // the refused one's number, so nothing is asked
    node.waiting.clear();
    now += 60 * MIN;
    await u();
    check(node.waiting.size === 1 && kept().endsWith('on its way'), `the first look brings it to the node (${node.waiting.size} waiting, ${kept()})`);
  }
  { // a send the node never got is refused after ten minutes. Its bytes reach a block later after all. A send made
    // again before the wallet has seen that would be a second payment: the person is asked first. Once the wallet has
    // seen the send in its block there is nothing to ask.
    const t = await start();
    const lost = [];
    dropped = (url, o) => posts(o) && lost.push(JSON.parse(o.body).tx) > 0;
    await send(t);
    await minutes(t, 11);
    check((await statuses(t))[0] === 'refused (not_taken)', `never shown for ten minutes: refused (${await statuses(t)})`);
    dropped = () => false;
    node.offer(W.unhex(lost[0]));
    node.mine();
    const again = await send(t);
    node.mine();
    check(/may have arrived/.test(again.error || '') && got() === 1n, `nothing is signed unasked while a refused send may be what used its number (${again.error || 'sent'}; paid ${got()})`);
    await t.tick();
    check((await statuses(t))[0] === 'in block 4' && t.events.some((e) => e.ev === 'landed'), `the refused send shows as landed (${await statuses(t)})`);
    const next = await send(t, '2');
    node.mine();
    check(!next.error && node.posts.at(-1).nonce === 1n && got() === 3n, `after that the next send goes unasked, with the next number (${next.error || node.posts.at(-1).nonce})`);
  }
  { // the same, but the wallet was away while 200 blocks went by, and the node's lookup is wrong when it comes back: one
    // wrong answer does not end the looking
    const t = await start();
    const lost = [];
    dropped = (url, o) => posts(o) && lost.push(JSON.parse(o.body).tx) > 0;
    await send(t);
    await minutes(t, 11);
    dropped = () => false;
    node.offer(W.unhex(lost[0]));
    node.mine();
    node.height += 200; now += 100 * MIN;
    node.blind = true;
    await t.tick();
    node.blind = false;
    now += 31 * MIN;
    await t.tick();
    check((await statuses(t))[0] === 'in block 4', `a refused send is looked for again after a long time away, and not once only (${await statuses(t)})`);
  }
  { // a send that stays refused is looked for always, once every half hour: whenever it lands, the list shows it
    const t = await start();
    const lost = [];
    dropped = (url, o) => posts(o) && lost.push(JSON.parse(o.body).tx) > 0;
    await send(t);
    await minutes(t, 11);
    dropped = () => false;
    const looks = async (min) => { node.asked.length = 0; now += min * MIN; await t.tick(); return node.asked.filter((p) => p === '/api/tx').length; };
    node.height += 5000;
    const seen = [await looks(31), await looks(1), await looks(31)];
    check(seen.join() === '1,0,1', `a refused send is asked about every half hour, however old (${seen})`);
    node.offer(W.unhex(lost[0])); node.mine();
    await looks(31);
    check(kept() === `in block ${node.height}` && got() === 1n, `and shows in its block when it lands after all (${kept()})`);
  }
  { // refused, then made again with other numbers in it, and the refused one lands after all: the new one can never
    // land, and says so; the same refused send made again is one send, not two
    const t = await start();
    const lost = [];
    dropped = (url, o) => posts(o) && lost.push(JSON.parse(o.body).tx) > 0;
    await send(t, '1');
    await minutes(t, 11);
    const same = await send(t, '1');
    check(!same.error && (await statuses(t)).join() === 'on its way', `a refused send made again takes its place (${same.error || await statuses(t)})`);
    await minutes(t, 11);
    await send(t, '2');
    dropped = () => false;
    node.offer(W.unhex(lost[0]));
    node.mine();
    await t.tick();
    check((await statuses(t)).join() === 'in block 4,refused (nonce_used_elsewhere)' && got() === 1n, `only one of two sends with one number lands (${await statuses(t)}; paid ${got()})`);
    const next = await send(t, '3'), sure = await t.call('wallet.send', { to, amount: '3', again_ok: true });
    check(/may have arrived/.test(next.error || '') && !sure.error, `the next send to the same person asks, and a yes sends it (${next.error || 'sent unasked'}; ${sure.error || 'sent'})`);
  }
  { // a node that says it is not up to date is not believed when it shows nothing
    const t = await start();
    dropped = (url, o) => posts(o);
    node.ready = false;
    await send(t);
    await minutes(t, 11);
    check((await statuses(t))[0] === 'on its way', `no refusal on the word of a node that is catching up (${await statuses(t)})`);
    node.ready = true;
    await t.tick();
    check((await statuses(t))[0] === 'refused (not_taken)', 'once it is up to date and still shows nothing, the send is refused');
  }
  { // two nodes behind one name, one of them a block behind
    const t = await start();
    const ahead = node, behind = new FakeNode(NET, CHAIN);
    behind.account(t.me).balance = 100n * COIN;
    await send(t);
    ahead.mine();
    route = (url) => (url.includes('/api/tx?') ? behind : ahead);
    await t.tick();
    check(kept() === 'on its way', `the number from the node ahead, the lookup from the node behind: no refusal (${kept()})`);
    route = () => ahead;
    await t.tick();
    check((await statuses(t))[0] === 'in block 4', 'the node ahead shows the block');
    route = () => behind;
    await t.tick();
    check((await statuses(t))[0] === 'in block 4', 'the node behind takes nothing back');
    route = (url) => (url.includes('/api/account') ? behind : ahead);
    const s = await send(t);
    ahead.mine();
    check(!s.error && ahead.posts.at(-1).nonce === 1n && got(ahead) === 2n, `a send in a block keeps its number, whatever a node behind says of the account (${s.error || ahead.posts.at(-1).nonce})`);
  }
  { // a block with a send in it leaves the chain long after the send was made: it is offered again, not given up, and
    // gets its ten minutes from then on
    const t = await start();
    const s = await send(t);
    node.mine();
    await t.tick();
    now += 30 * MIN;
    node.mined.delete(s.id); node.blocks.set(4, []);
    dropped = (url, o) => posts(o);
    Object.assign(node.account(t.me), { balance: 100n * COIN, nonce: 0n });
    node.account(toHex).balance = 0n;
    await t.tick();
    check((await statuses(t))[0] === 'on its way', `out of its block again: on its way (${await statuses(t)})`);
    await minutes(t, 5);
    check(kept() === 'on its way', `and not given up five minutes later (${kept()})`);
    dropped = () => false;
    await minutes(t, 2);
    node.mine();
    await t.tick();
    check((await statuses(t))[0] === 'in block 5' && got() === 1n, `and it lands again, once (${await statuses(t)}; paid ${got()})`);
  }
  { // the tab goes away right after the send was written down and before the node got it: the next visit offers it
    const t = await start();
    dropped = (url, o) => posts(o);
    const s = await send(t);
    dropped = () => false;
    tabs = [];
    const u = await tab();
    await u.call('wallet.unlock', { password: PW });
    await settle();
    await minutes(u, 2);
    node.mine();
    await u.tick();
    check(!s.error && (await statuses(u)).join() === 'in block 4' && got() === 1n, `a send written down is sent, once (${await statuses(u)}; paid ${got()})`);
  }
  { // two tabs send at the same moment: two numbers, two sends, both kept
    const t = await start(), u = await tab();
    await u.call('wallet.unlock', { password: PW });
    await settle();
    const [a, b] = await Promise.all([send(t, '1'), send(u, '2')]);
    node.mine();
    await t.tick();
    check(!a.error && !b.error && node.posts.map((x) => x.nonce).join() === '0,1' && got() === 3n, `two tabs never sign one number (${a.error || b.error || node.posts.map((x) => x.nonce)})`);
    check((await statuses(u)).join() === 'in block 4,in block 4', 'both tabs keep both sends');
  }
  { // a browser without Web Locks cannot keep two tabs apart: it sends nothing and writes over no list; the rest works
    const t = await start(), u = await tab();
    await u.call('wallet.unlock', { password: PW });
    await send(t);
    const list = data.get(KEY('sends'));
    delete navigator.locks;
    const s = await send(u, '2');
    check(/two tabs/.test(s.error || '') && node.posts.length === 1, `without Web Locks nothing is sent, and the wallet says why (${s.error || 'sent'})`);
    node.mine();
    await u.tick();
    check(data.get(KEY('sends')) === list, 'and a look changes nothing in the list');
    const b = await u.call('wallet.balance'), q = await u.call('wallet.quote', { to, amount: '1' });
    check(b.balance_goose === '98.99' && q.enough === true && (await statuses(u)).length === 1, `the balance, the quote and Activity still answer (${b.balance_goose}, ${q.enough})`);
  }
  { // the key file is replaced from another tab: this tab locks, and signs nothing with the key it still held
    const t = await start(), u = await tab();
    const other = W.sealKeyfile(W.keysFromSecret(new Uint8Array(32).fill(5)), NET, PW);
    const mine = data.get(KEY('keyfile'));
    here.run(u, () => localStorage.setItem(KEY('keyfile'), other));
    check(await t.wallet() === 'locked' && t.events.some((e) => e.ev === 'locked' && e.why === 'elsewhere'), 'a key file put in place by another tab locks this one');
    data.set(KEY('keyfile'), mine);
    await t.call('wallet.unlock', { password: PW });
    data.set(KEY('keyfile'), other);   // and the browser has not told this tab yet
    const s = await send(t);
    check(s.code === 'locked' && node.posts.length === 0 && await t.wallet() === 'locked', `nothing is signed with the key of a key file that is gone (${s.error || 'sent'})`);
    data.set(KEY('keyfile'), mine);
    whileArgon = () => { whileArgon = () => {}; data.set(KEY('keyfile'), other); };   // while the password is checked
    await t.call('wallet.unlock', { password: PW });
    check((await send(t)).code === 'locked' && node.posts.length === 0, 'a wallet opened from a key file that was replaced meanwhile sends nothing');
    data.set(KEY('keyfile'), mine);
    await t.call('wallet.unlock', { password: PW });
    const pw = await t.call('wallet.password', { password: PW, new_password: PW + '2' });
    check(!pw.error && !(await send(t)).error && node.posts.length === 1, `the wallet's own new password locks nothing (${pw.error || 'ok'})`);
    data.clear();
    fire(t, 'storage', { key: null });
    check(await t.wallet() === 'none' && t.events.at(-1).why === 'elsewhere', `a storage cleared from another tab locks this one (${await t.wallet()})`);
  }
  { // what this browser kept as the sends or the contacts is no list any more: it counts as empty, and the wallet works
    const t = await start();
    for (const raw of ['{"a":1}', '42', '"text"', 'null', 'not JSON', '[null,7,{"id":5}]']) {
      data.set(KEY('sends'), raw);
      data.set(KEY('contacts'), raw);
      const said = [await t.call('wallet.balance'), await t.call('wallet.activity'), await t.call('contacts.list')];
      check(!said.some((x) => x.error) && !said[1].items.length && !said[2].contacts.length, `kept lists that read ${raw} stop nothing (${said.map((x) => x.error || 'ok')})`);
    }
    data.set(KEY('sends'), '{}');
    data.set(KEY('contacts'), '{}');
    const s = await send(t), c = await t.call('contacts.save', { name: 'Friend', address: to });
    check(!s.error && !c.error && kept() === 'on its way' && c.contacts.length === 1, `and new ones are kept again (${s.error || c.error || 'ok'})`);
  }
  { // another wallet used this browser before: its refused send does not hold this wallet's sends back
    const t = await start();
    node.account(t.me).nonce = 1n;
    data.set(KEY('sends'), JSON.stringify([{ id: '3'.repeat(64), from: W.keysFromSecret(new Uint8Array(32).fill(5)).address, nonce: '0', amount: '100000000', fee: '1000000', other: to, time: now / 1000, height: null, status: 'refused (not_taken)', refusedAt: 3, ask: true }]));
    const s = await send(t);
    check(!s.error && node.posts.at(-1).nonce === 1n, `another wallet's refused send is not this wallet's doubt (${s.error || node.posts.at(-1).nonce})`);
  }
  { // a line from before the sender was written down counts as this wallet's: refused, and its number used since, it is
    // asked about like any other, once
    const t = await start(), ask = () => t.call('wallet.quote', { to, amount: '1' }).then((q) => typeof q.maybe_paid);
    node.account(t.me).nonce = 1n;
    data.set(KEY('sends'), JSON.stringify([{ id: '4'.repeat(64), nonce: '0', amount: '100000000', fee: '1000000', other: to, time: now / 1000, height: null, status: 'refused (not_taken)', ask: true }]));
    const before = await ask(), s = await t.call('wallet.send', { to, amount: '1', again_ok: true });
    check(before === 'string' && !s.error && await ask() === 'object', `an old line that was refused is asked about too, once (${before}, ${s.error || 'sent'})`);
  }
  { // enough or not is decided in the page: the node's quote is not asked, and its word is not needed
    const t = await start();
    const q = await t.call('wallet.quote', { to, amount: '1' }), much = await t.call('wallet.quote', { to, amount: '1000' });
    check(q.enough === true && !node.asked.includes('/api/quote'), 'the quote does not ask the node whether it is enough');
    check(much.enough === false && /not enough GOOSE/.test(much.why || ''), `more than the balance is not enough, whatever a node says (${much.enough}, ${much.why})`);
    check((await t.call('wallet.quote', { to, amount: '0' })).enough === false, 'nothing is not an amount');
  }

  // ---------------------------------------------------------------- Activity
  const other = W.keysFromSecret(new Uint8Array(32).fill(7)), otherHex = W.hex(W.decodeAddress(other.address));
  const signed = (toAddr, nonce, n) => W.buildSend({ netId: NET, chainId: W.unhex(CHAIN) }, other, W.unhex(toAddr), n * COIN, 1000000n, nonce);
  const pay = (t, nonce, n) => { node.account(otherHex).balance += 100n * COIN; node.offer(W.unhex(signed(t.me, nonce, n).tx)); node.mine(); };
  const lines = async (x) => (await x.call('wallet.activity')).items.map((i) => `${i.kind} ${i.amount_goose} ${i.other === other.address ? 'other' : i.other === to ? 'to' : '?'} ${i.status}`).join(', ');
  { // GOOSE from someone else shows in Activity with its sender, once; still there after a reload, and with a node from
    // before 1.0.6 Activity is this browser's own sends
    const t = await start();
    pay(t, 0n, 3n);
    await send(t); node.mine(); await t.tick();
    const both = 'sent 1 to in block 5, received 3 other in block 4';
    check((await lines(t)) === both, `received and sent, newest first, each once (${await lines(t)})`);
    const again = await tab();
    await again.call('wallet.unlock', { password: PW });
    check((await lines(again)) === both, `the same after a reload (${await lines(again)})`);
    data.delete(KEY('sends'));
    check((await lines(again)) === both, `a send this browser has no record of (another device) shows too (${await lines(again)})`);
    // a reorganisation takes block 4 and puts another payment in its place
    const gone = node.blocks.get(4)[0];
    node.blocks.set(4, []); node.mined.delete(gone.id); node.account(otherHex).nonce = 0n;
    pay(t, 0n, 2n);
    check((await lines(again)) === 'received 2 other in block 6, sent 1 to in block 5', `a payment whose block left the chain goes (${await lines(again)})`);
    // a block that does not check shows nothing, and the rest stays
    const honest = node.block.bind(node);
    node.block = (h) => { const b = honest(h); return h === 6 ? { ...b, block: b.block.slice(0, -2) + (b.block.endsWith('00') ? '01' : '00') } : b; };
    const third = await tab();
    await third.call('wallet.unlock', { password: PW });
    check((await lines(third)) === 'sent 1 to in block 5', `a block that does not check is left out (${await lines(third)})`);
    node.block = honest;
    check((await lines(third)).startsWith('received 2 other'), 'and is read at the next look');
    node.history = false;
    const old = await tab();
    await old.call('wallet.unlock', { password: PW });
    check((await lines(old)) === '', `a node without the list: this browser's own sends only (${await lines(old)})`);
  }
  { // another payment takes the place of one in the same block (a reorganisation): the newest blocks are read again
    const t = await start();
    pay(t, 0n, 3n);
    await lines(t);
    node.height--; node.account(otherHex).nonce = 0n;
    pay(t, 0n, 2n);
    check((await lines(t)) === 'received 2 other in block 4', `a block that changed is read again (${await lines(t)})`);
  }
  { // a refused send landed after all, and the list has not looked yet: Activity shows the block's line, not "refused"
    const t = await start();
    const lost = [];
    dropped = (url, o) => posts(o) && lost.push(JSON.parse(o.body).tx) > 0;
    await send(t);
    await minutes(t, 11);
    dropped = () => false;
    node.offer(W.unhex(lost[0])); node.mine();
    check(kept().startsWith('refused') && (await lines(t)) === 'sent 1 to in block 4', `a send in a block is never shown as refused (${kept()}; ${await lines(t)})`);
  }
  { // two devices with one wallet, two sends in one block, and one that arrived: the same lines, order and times on both
    const t = await start();
    pay(t, 0n, 3n);
    now += 600 * MIN;   // this device's clock is not the chain's
    await send(t, '1'); await send(t, '2'); node.mine(); await t.tick();
    const list = async () => JSON.stringify((await t.call('wallet.activity')).items.map(({ old, ...x }) => x));
    const one = await list(), order = await lines(t);
    data.delete(KEY('sends'));
    check(one === await list() && order === 'sent 2 to in block 5, sent 1 to in block 5, received 3 other in block 4', `two devices show the same Activity (${order})`);
  }
  { // the node's list comes late: what it holds was in the chain before the wallet looked, and is marked old (the screens
    // show it without a toast); what lands after the list came is not
    const t = await start();
    pay(t, 0n, 3n);
    dropped = (url) => url.includes('/api/history');
    check((await lines(t)) === '', `no list yet: no line (${await lines(t)})`);
    dropped = () => false;
    const late = (await t.call('wallet.activity')).items;
    pay(t, 1n, 2n);
    const next = (await t.call('wallet.activity')).items;
    check(late.length === 1 && late[0].old === true, `a payment the late list brings is old (${late.map((i) => i.old)})`);
    check(next.length === 2 && next[0].old === false && next[1].old === true, `the next payment is news (${next.map((i) => i.old)})`);
  }
  { // another wallet used this browser before: its sends are not this wallet's lines, and their landing is not told here
    const t = await start(), theirs = signed(toHex, 0n, 1n);
    data.set(KEY('sends'), JSON.stringify([{ id: theirs.txid, from: other.address, raw: theirs.tx, nonce: '0', amount: `${COIN}`, fee: '1000000', other: to, time: now / 1000, height: null, status: 'on its way' }]));
    node.account(otherHex).balance = 100n * COIN;
    await minutes(t, 12);
    check(kept() === 'on its way' && node.posts.length === 0, `another wallet's send waits for that wallet: neither offered nor refused (${kept()})`);
    node.offer(W.unhex(theirs.tx)); node.mine();
    await t.tick();
    check(JSON.parse(data.get(KEY('sends')))[0].status === 'in block 4' && (await lines(t)) === '' && !t.events.some((e) => e.ev === 'landed'), `another wallet's send is neither shown nor announced (${await lines(t)})`);
  }

  // ---------------------------------------------------------------- locks
  { // three hours asleep (no timer ran), then a key press: the wallet locks, the key press does not renew it
    const t = await start();
    now += 180 * MIN;
    fire(t, 'keydown');
    t.idleTimer();
    check(await t.wallet() === 'locked' && t.events.some((e) => e.ev === 'locked' && e.why === 'idle'), 'a key press after the idle time locks the wallet');
    await t.call('wallet.unlock', { password: PW });
    now += 180 * MIN;
    await t.call('app.touch');
    check(await t.wallet() === 'locked', 'so does a touch from the screens');
    await t.call('wallet.unlock', { password: PW });
    now += 10 * MIN; fire(t, 'pointerdown'); now += 10 * MIN; t.idleTimer();
    check(await t.wallet() === 'open', 'a wallet in use stays open');
    now += 16 * MIN; t.idleTimer();
    check(await t.wallet() === 'locked', 'and locks after 15 minutes without use');
  }
  { // the clock is set back a day: the idle lock still comes 15 minutes after the last use
    const t = await start();
    now -= 24 * 60 * MIN;
    t.idleTimer();
    now += 14 * MIN; t.idleTimer();
    check(await t.wallet() === 'open', 'a clock set back locks nothing by itself');
    now += 2 * MIN; t.idleTimer();
    check(await t.wallet() === 'locked', 'and does not hold the idle lock off');
  }
  { // the browser's storage is full: "Lock now" still locks this page, and answers
    const t = await start(), set = localStorage.setItem;
    localStorage.setItem = () => { throw new Error('QuotaExceededError'); };
    const r = await t.call('wallet.lock');
    localStorage.setItem = set;
    check(!r.error && await t.wallet() === 'locked', `a full storage does not stop the lock (${r.error || 'locked'})`);
  }
  { // locking one tab locks the others; leaving the page locks it
    const t = await start(), u = await tab();
    await u.call('wallet.unlock', { password: PW });
    await t.call('wallet.lock');
    check(await u.wallet() === 'locked' && u.events.some((e) => e.ev === 'locked'), 'a lock in one tab locks the other tab');
    await u.call('wallet.unlock', { password: PW });
    fire(u, 'pagehide');
    check(await u.wallet() === 'locked' && u.events.filter((e) => e.ev === 'locked').length === 2, 'leaving the page locks the wallet');
  }
  { // window.goose cannot be replaced, and neither can its functions
    const t = await start(), G = t.window.goose, call = G.call;
    try { G.call = () => 'changed'; } catch { /* refused */ }
    try { t.window.goose = { call: () => 'changed' }; } catch { /* refused */ }
    check(t.window.goose === G && G.call === call, 'window.goose is fixed');
  }

  // ---------------------------------------------------------------- the key file
  { // one Argon2 run makes a wallet; a key file that asks for more than 64 MiB is refused before any run; a device
    // without the memory is told so in plain words
    argon = 0;
    const t = await start();
    check(argon === 1, `making a wallet runs Argon2 once (${argon})`);
    await t.call('wallet.lock');
    const file = data.get(KEY('keyfile'));
    data.set(KEY('keyfile'), file.replace('"m_kib": 65536', '"m_kib": 131072'));
    const big = await t.call('wallet.unlock', { password: PW });
    check(argon === 1 && /64 MiB/.test(big.error || ''), `a key file over 64 MiB is refused unopened (${big.error}; runs ${argon})`);
    data.set(KEY('keyfile'), file);
    noMemory = true;
    const none = await t.call('wallet.unlock', { password: PW });
    check(/memory/.test(none.error || ''), `out of memory is said in plain words (${none.error})`);
    noMemory = false;
    check(!(await t.call('wallet.unlock', { password: PW })).error, 'and the wallet opens when the memory is there');
  }

  // ---------------------------------------------------------------- the screens (ui/app.js), with a page made of stand-ins
  {
    // every element is the same kind of stand-in: it remembers what is put on it and answers anything else with nothing
    const els = new Map(), handlers = {};
    const el = (sel) => {
      if (!els.has(sel)) {
        const e = { id: sel[0] === '#' ? sel.slice(1) : '', value: '', checked: false, disabled: false, hidden: false, textContent: '', innerHTML: '', className: '', dataset: {}, style: { setProperty() {} },
          classList: { add() {}, remove() {}, toggle() {}, contains: () => false }, files: [], offsetHeight: 0, gone: false, remove() { this.gone = true; } };
        els.set(sel, new Proxy(e, { get: (o, k) => (k in o ? o[k] : k === 'closest' ? (s) => (s === '[data-act]' && o.dataset.act ? els.get(sel) : null)
          : k === 'querySelector' ? el : k === 'querySelectorAll' ? () => [] : k === 'children' ? [0, 1, 2, 3].map((i) => el(`${sel} child ${i}`)) : typeof k === 'symbol' ? undefined : () => undefined) }));
      }
      return els.get(sel);
    };
    const asked = [];
    let state = 'none', items = [];
    const listeners = {};
    const goose = {
      on: (ev, fn) => { (listeners[ev] = listeners[ev] || []).push(fn); },
      call: async (name, args) => {
        asked.push({ name, ...args });
        if (name === 'app.info') return { edition: 'mini', version: 'test', net: NET, wallet: state, protected: true, passphrase: false, address: state === 'none' ? null : to, links: {} };
        if (name === 'wallet.create') { state = 'open'; return { address: to, words: Array.from({ length: 24 }, (_, i) => `word${i + 1}`).join(' '), warnings: [] }; }
        if (name === 'wallet.check_address') return { address: args.to, own: false, reserved: null, reserved_warning: null };
        if (name === 'wallet.quote') return { to: args.to, amount_goose: args.amount, fee_goose: '0.01', total_goose: '0', enough: true, why: null };
        if (name === 'wallet.activity') return { items };
        if (name === 'wallet.balance') throw new Error('the goose pool did not answer');
        return {};
      },
    };
    const page = vm.createContext({
      console, setTimeout: (fn, ms, ...a) => (ms < 6000 ? real.setTimeout(fn, 0, ...a) : 0),   // waits pass at once, and a toast stays
      clearTimeout, setInterval: () => 0, clearInterval() {}, requestAnimationFrame() {}, scrollTo() {},
      matchMedia: () => ({ matches: false, addEventListener() {} }), addEventListener() {}, location: { reload() {}, hash: '' }, ResizeObserver: class { observe() {} disconnect() {} }, goose,
      document: { querySelector: el, querySelectorAll: () => [], createElement: () => el(`new ${els.size}`), body: el('body'), documentElement: el('html'),
        addEventListener: (ev, fn) => { handlers[ev] = fn; } },
    });
    page.window = page;
    for (const f of ['mascot.js', 'art.js', 'app.js']) vm.runInContext(readFileSync(join(UI, f), 'utf8'), page, { filename: f });
    await settle();
    const input = async (id, value) => { el(`#${id}`).value = value; handlers.input({ target: el(`#${id}`) }); await settle(); };
    const quotes = () => asked.filter((x) => x.name === 'wallet.quote').map((x) => x.amount);
    const hint = () => el('#s-amt-msg').textContent;

    // amounts: a comma for the decimals is read; "1,000" is asked again, never guessed; two kinds of mark are refused
    await input('s-to', to);
    await input('s-amt', '2.5');
    await input('s-amt', '0,5');
    check(quotes().join() === '2.5,0.5', `0,5 is half a GOOSE (${quotes()})`);
    check(hint() === '', `no "You can spend 0.00" while nobody has told the balance (${hint()})`);
    await input('s-amt', '1,000');
    check(quotes().at(-1) !== '1,000' && quotes().at(-1) !== '1.000' && /comma/.test(hint()), `1,000 is not guessed, and the screen says why (${quotes()}; ${hint()})`);
    const before = quotes().length;
    for (const both of ['1,000.5', '1.000,5', '1,5,5']) await input('s-amt', both);
    check(quotes().length === before && /Type an amount/.test(hint()), `a comma and a point together are refused (${quotes()}; ${hint()})`);
    await input('s-amt', '1,0000');
    check(quotes().at(-1) === '1.0000', `a zero at the end makes it decimals (${quotes()})`);

    // a new wallet's 24 words are on the setup screen when the idle lock comes: they go, and the unlock screen shows
    const click = async (act) => { const b = el(`button ${act}`); b.dataset.act = act; handlers.click({ target: b, preventDefault() {} }); await settle(); };
    const form = async (name) => { const f = el(`form ${name}`); f.dataset.form = name; handlers.submit({ target: f, preventDefault() {} }); await settle(); };
    await click('g-new');
    el('#g-pw').value = el('#g-pw2').value = PW;
    await form('g-pass');
    check(el('#root').innerHTML.includes('word24'), 'the new wallet shows its 24 words');
    state = 'locked';
    (listeners.locked || []).forEach((fn) => fn({ why: 'idle' }));
    await settle();
    check(!el('#root').innerHTML.includes('word24') && el('#root').innerHTML.includes('data-form="unlock"'), 'the idle lock takes the 24 words off the setup screen');
    check(/autocorrect="off"/.test(/<textarea[^>]*id="g-rw"[^>]*>/.exec(readFileSync(join(UI, 'app.js'), 'utf8'))[0]), 'the box for the 24 words takes no help from the keyboard');

    // in the wallet: a payment that Activity brings late and marks old gets no toast; the next one does
    state = 'open';
    await form('unlock');
    const toasts = () => [...els.values()].filter((e) => e.innerHTML.startsWith('<b>From ') && !e.gone).length;
    const line = (id, more) => ({ kind: 'received', amount_goose: '3', other: to, id: id.repeat(64), height: 4, time: 1, status: 'in block 4', ...more });
    const look = async (list) => { items = list; listeners.block.forEach((fn) => fn({ height: 5, time: 5 })); await settle(); };
    await look([line('a', { old: true })]);
    check(toasts() === 0, 'an old payment that shows late is not announced');
    await look([line('b'), line('a', { old: true })]);
    check(toasts() === 1, `a new payment is (${toasts()})`);
    // a balance nobody has told is no 0, and a send whose number another one used may still have arrived
    await click('activity');
    check(el('#sheet-root').innerHTML.includes('data-b="held">–<') && el('#sheet-root').innerHTML.includes('data-b="drip">–<'), 'no 0.00 where no balance was read');
    listeners.refused.forEach((fn) => fn({ id: 'c'.repeat(64), code: 'nonce_used_elsewhere' }));
    const said = [...els.values()].map((e) => e.innerHTML).find((h) => h.startsWith('<b>A send was refused'));
    check(said.includes('Check with the person you paid before you pay again.') && !said.includes('never'), `the refusal does not say too much (${said})`);
    state = 'locked';
    await click('lock');
    check(el('#root').innerHTML.includes('data-form="unlock"') && toasts() === 0, `"Lock now" takes the toasts, with their amounts and addresses, off the screen (${toasts()} left)`);
  }
} finally {
  rmSync(stage, { recursive: true, force: true });
}

console.log(`web wallet safer sends: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
