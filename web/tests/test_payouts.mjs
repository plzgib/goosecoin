// What mining pays a wallet is counted as mining: the whole app (ui/app.js) in a tiny page, with a made-up window.goose and the
// clock at 15:00 on 25 December 2026. A pool block's payout is a line of the kind "payout"; a "received" line is a payment and
// never counts.   sh web/tests/run.sh
import { runInContext } from 'node:vm';
import { SCRIPTS, page } from './dom.mjs';

let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const at = (day, hour = 9) => new Date(2026, 11, day, hour).getTime() / 1000, NOW = at(25, 15) * 1000;
class Clock extends Date { constructor(...a) { if (a.length) super(...a); else super(NOW); } static now() { return NOW; } }
const FROM = 'goose1' + 'q'.repeat(39);
let height = 100;
const line = (kind, amount_goose, time = at(25), more = {}) => ({ kind, amount_goose, other: null, id: null, height: ++height, time, status: 'in block ' + height, ...more });
const payment = (n, amount, more = {}) => line('received', amount, at(25), { other: FROM, id: String(n).repeat(64), ...more });

// the wallet, open and mining for the pool, with `first` in its activity; come(lines) brings new ones with the next block
async function wallet(first, toasts = true) {
  let items = first;
  const subs = {};
  const say = {
    'app.info': { edition: 'mini', version: 'test', net: 'goosecoin-3-test', wallet: 'open', protected: true, passphrase: false, address: 'goose1' + 'p'.repeat(39), links: {} },
    'mining.status': { on: true, threads: 2, max_threads: 4, hashrate: 900, mode: 'pool', pool: 'the pool', shares: 5, blocks: 0, state: 'mining' },
    'wallet.balance': { balance_goose: '50', held_goose: '0', dripping_goose: '0', nonce: 0, height, source: 'reported by the pool' },
    'pool.stats': { hashrate: 9000, miners: 2, miners_all_time: 3, window_shares: 40, shares: { day: 50 }, blocks: { day: 6, all: 70 }, list: [] },
    'settings.get': { threads: 2, max_threads: 4, mining_toasts: toasts, pool_url: 'https://pool.test' },
    'chain.status': { height, synced: true, peers: null, source: 'the pool', block_seconds: 30, tip_time: at(25, 15) },
  };
  const goose = { on: (ev, fn) => (subs[ev] ||= []).push(fn), call: async (name) => JSON.parse(JSON.stringify(name === 'wallet.activity' ? { items } : say[name] || {})) };
  const p = page('#mine', { goose, Date: Clock, performance: { now: () => 0 }, setTimeout: () => 0 });   // no wait ends, so a toast stays
  for (const f of SCRIPTS) {
    if (f === 'app.js') runInContext('GOOSE_RAID.createRaid = () => new Proxy({}, { get: () => () => [0, 0] })', p.window);   // the campus is not drawn
    p.run(f);
  }
  await p.settle();
  const $$ = (s) => p.document.querySelectorAll(s), text = (k) => p.document.querySelector(`[data-b="${k}"]`)?.textContent;
  const w = { $$, come: async (...lines) => { items = [...lines, ...items]; subs.block.forEach((fn) => fn({ height, time: at(25, 15) })); await p.settle(); },
    tab: async (t) => { p.go(t); await p.settle(); }, click: async (el) => { p.click(el); await p.settle(); }, toasts: () => $$('.toast').map((t) => t.textContent),
    // every number that says what mining brought: [Mined today, Today, This week, All time], [Earned this session, its words], Earned today
    mine: () => ['m-day', 'p-day', 'p-week', 'p-all'].map(text).join(' '), session: () => text('m-earn') + ' ' + text('m-earn-d'),
    today: async () => { await w.tab('wallet'); const t = text('t-day'); await w.tab('mine'); return t; } };
  return w;
}
const NONE = '+0.0000 +0.0000 +0.0000 +0.0000', NO_PAY = '+0.0000 0 payouts reached you';
const same = (got, want, what) => check(got === want, `${what}: ${got}, not ${want}`);

// payouts and mined blocks count in every total; "today" starts at midnight and "this week" six days before it
for (const kind of ['payout', 'mined', 'pool']) {
  const w = await wallet([line(kind, '1.5'), line(kind, '0.25', at(25, 0)), line(kind, '2', at(25, 0) - 1), line(kind, '4', at(19, 0)), line(kind, '8', at(19, 0) - 1)]);
  same(w.mine(), '+1.7500 +1.7500 +7.7500 +15.7500', `${kind}: Mined today, and what mining brought today, this week and in all`);
  same(await w.today(), '+1.75', `${kind}: Earned today`);
  same(w.session(), NO_PAY, `${kind}: what was there when the wallet opened is not of this session`);
  await w.come(line(kind, '0.5'));
  await w.come(line(kind, '0.125'), line(kind, '0.0625'));
  same(w.session(), '+0.6875 3 payouts reached you', `${kind}: Earned this session`);
  same(w.mine(), '+2.4375 +2.4375 +8.4375 +16.4375', `${kind}: the totals after three more`);
}

// a payment is not mining: with a sender, without one, or late; nor is one without a sender in the same block as a payout
{
  const w = await wallet([payment('a', '3'), line('received', '5'), line('closed', '7')]);
  await w.come(payment('b', '3'), line('received', '5'));
  same(w.mine(), NONE, 'payments count in no total of mining');
  same(await w.today(), '+0.00', 'payments are not in Earned today');
  same(w.session(), NO_PAY, 'payments are not in Earned this session');
  const pay = line('payout', '0.5'), beside = { height: pay.height, status: pay.status };
  await w.come(line('received', '9', at(25), beside), payment('c', '11', beside), pay);
  same(w.mine(), '+0.5000 +0.5000 +0.5000 +0.5000', 'of a block with a payout and two payments only the payout counts');
  same(w.session(), '+0.5000 1 payout reached you', 'and only the payout is of this session');
  const pool = line('pool', '0.25');
  await w.come(line('received', '9', at(25), { height: pool.height, status: pool.status }), pool);
  same(w.mine(), '+0.7500 +0.7500 +0.7500 +0.7500', 'nor does a payment without a sender beside a goose pool payout');
  same(w.session(), '+0.7500 2 payouts reached you', 'in this session either');
  const v = await wallet([line('vault', '6')]);
  same(v.mine(), NONE, 'a science vault release is not mining');
  same(await v.today(), '+6.00', 'but it is in Earned today');
}

// the words: a pool's payout is no block this wallet found, and it has a name of its own
{
  const wrong = /^You found|Mined a block|Block reward|goose pool|^payout/i;   // "goose pool" is the science side; "payout" alone is the raw kind
  const w = await wallet([payment('a', '3')]);
  await w.come(line('payout', '0.5'));
  check(w.toasts().some((t) => t.includes('+0.50 GOOSE')) && !w.toasts().some((t) => wrong.test(t)), `a payout's toast tells the amount, by its right name (${w.toasts()})`);
  await w.come(line('payout', '0.25'));
  check(!w.toasts().some((t) => wrong.test(t)), `so do two payouts' (${w.toasts()})`);
  await w.tab('wallet');
  const names = () => w.$$('#w-feed b').map((b) => b.textContent), run = w.$$('#w-feed [data-act="act-grp"]')[0];
  if (run) await w.click(run);
  check(names().length > 2 && !names().some((n) => wrong.test(n)), `Activity names each payout, and not as a block found (${names()})`);
  const m = await wallet([]);
  await m.come(line('mined', '2'));
  check(m.toasts().some((t) => t.startsWith('You found a block')), `a block this wallet mined is still told as found (${m.toasts()})`);
}
// a payout is as quiet as the pool's others: a toast only when the person asked for them in Settings
{
  const w = await wallet([], false);
  await w.come(line('payout', '0.5'));
  same(w.toasts().join(), '', 'no toast for a payout while mining toasts are off');
  await w.come(payment('a', '3'));
  check(w.toasts().length === 1, `a payment still has one (${w.toasts()})`);
}

console.log(`payouts: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
