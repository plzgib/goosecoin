// What mining pays a wallet is counted as mining: the whole app (ui/app.js) in a tiny page, with a made-up window.goose and the
// clock at 15:00 on 25 December 2026. A pool block's payout is a line of the kind "payout"; a "received" line is a payment and
// never counts. Where the wallet keeps totals (wallet.activity's totals), they are what the tiles show.   sh web/tests/run.sh
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { createContext, runInContext } from 'node:vm';
import { SCRIPTS, UI, page } from './dom.mjs';

let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const at = (day, hour = 9) => new Date(2026, 11, day, hour).getTime() / 1000;
let NOW = at(25, 15) * 1000;
class Clock extends Date { constructor(...a) { if (a.length) super(...a); else super(NOW); } static now() { return NOW; } }
const FROM = 'goose1' + 'q'.repeat(39);
let height = 100;
const line = (kind, amount_goose, time = at(25), more = {}) => ({ kind, amount_goose, other: null, id: null, height: ++height, time, status: 'in block ' + height, ...more });
const payment = (n, amount, more = {}) => line('received', amount, at(25), { other: FROM, id: String(n).repeat(64), ...more });

// the wallet, open and mining for the pool, with `first` in its activity; come(lines) brings new ones with the next block.
// `kept` is wallet.activity's totals (none: an engine that keeps none)
async function wallet(first, toasts = true, kept) {
  let items = first, totals = kept, held = null, down = false;
  const subs = {};
  const say = {
    'app.info': { edition: 'mini', version: 'test', net: 'goosecoin-3-test', wallet: 'open', protected: true, passphrase: false, address: 'goose1' + 'p'.repeat(39), links: {} },
    'mining.status': { on: true, threads: 2, max_threads: 4, hashrate: 900, mode: 'pool', pool: 'the pool', shares: 5, blocks: 0, state: 'mining' },
    'wallet.balance': { balance_goose: '50', held_goose: '0', dripping_goose: '0', nonce: 0, height, source: 'reported by the pool' },
    'pool.stats': { hashrate: 9000, miners: 2, miners_all_time: 3, window_shares: 40, shares: { day: 50 }, blocks: { day: 6, all: 70 }, list: [] },
    'settings.get': { threads: 2, max_threads: 4, mining_toasts: toasts, pool_url: 'https://pool.test' },
    'chain.status': { height, synced: true, peers: null, source: 'the pool', block_seconds: 30, tip_time: at(25, 15) },
  };
  const answer = (name) => JSON.parse(JSON.stringify(name === 'wallet.activity' ? { items, totals } : say[name] || {}));
  // held: wallet.activity answers only when the test lets it, with what the wallet held when it was asked
  const goose = { on: (ev, fn) => (subs[ev] ||= []).push(fn), call: (name) => { if (down && name === 'wallet.activity') return Promise.reject(new Error('no answer')); const a = answer(name); return held && name === 'wallet.activity' ? new Promise((r) => held.push(() => r(a))) : Promise.resolve(a); } };
  const p = page('#mine', { goose, Date: Clock, performance: { now: () => 0 }, setTimeout: () => 0 });   // no wait ends, so a toast stays
  for (const f of SCRIPTS) {
    if (f === 'app.js') runInContext('GOOSE_RAID.createRaid = () => new Proxy({}, { get: () => () => [0, 0] })', p.window);   // the campus is not drawn
    p.run(f);
  }
  await p.settle();
  const $$ = (s) => p.document.querySelectorAll(s), text = (k) => p.document.querySelector(`[data-b="${k}"]`)?.textContent;
  const block = async () => { subs.block.forEach((fn) => fn({ height, time: at(25, 15) })); await p.settle(); };
  const w = { say, $$, block, come: async (...lines) => { items = [...lines, ...items]; await block(); },
    keep: async (next) => { totals = next; await block(); },
    fail: (on) => { down = on; },
    hold: () => { held = []; }, release: async (i) => { held[i]?.(); await p.settle(); },
    // what is under the totals: [Mined today, Today, This week, All time], and the sentence under the last three
    under: () => ['m-day-d', 'p-day-d', 'p-week-d', 'p-all-d'].map(text).join(' | '), source: () => text('p-src'),
    lock: async () => { say['app.info'].wallet = 'locked'; subs.locked.forEach((fn) => fn({})); await p.settle(); },
    // the unlock screen opens another wallet: its own address, list and totals
    open: async (address, next, sums) => { Object.assign(say['app.info'], { wallet: 'open', address }); items = next; totals = sums; p.submit(p.document.querySelector('[data-form="unlock"]')); await p.settle(); },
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

// the totals the wallet keeps (wallet.activity's totals) are what the tiles show, not the list, which holds 200 lines
const sums = (mining, pool = '0', vault = '0') => ({ mining, pool, vault });
const keptFrom = (since, today, week = today, all = week) => ({ since, today, week, all });
const NOTHING = keptFrom(at(25, 12), sums('0'));
const UNDER = 'GOOSE since midnight | GOOSE | GOOSE | GOOSE';
{
  const k = keptFrom(at(1), sums('10', '2', '4'), sums('20', '3', '5'), sums('30', '4', '6'));
  const w = await wallet([line('payout', '0.5'), line('vault', '0.25')], true, k);
  same(w.mine(), '+12.0000 +12.0000 +23.0000 +34.0000', 'totals beat a shorter list: RandomX and goose pool, not the vault');
  same(await w.today(), '+16.00', 'Earned today is today\'s total with the vault');
  same(w.session(), NO_PAY, 'this session is not taken from the totals');
  same(w.under(), 'GOOSE since midnight | GOOSE | GOOSE | GOOSE since 1 December 2026', 'counting began before this week: only All time says since when');
  await w.come(line('payout', '1'));
  await w.keep(keptFrom(at(1), sums('11', '2', '4'), sums('21', '3', '5'), sums('31', '4', '6')));
  same(w.mine(), '+13.0000 +13.0000 +24.0000 +35.0000', 'new totals are shown with the next block');
  same(w.session(), '+1.0000 1 payout reached you', 'and the new line is of this session');
}
// after an upgrade the totals start at zero, under what the list still holds: they are shown, with since when
{
  const w = await wallet([line('payout', '5'), line('pool', '1')], true, NOTHING);
  same(w.mine(), NONE, 'totals that are zero are not filled up from the list');
  same(await w.today(), '+0.00', 'nor is Earned today');
  same(w.under(), Array(4).fill('GOOSE since 25 December 2026').join(' | '), 'counting began today: every total says since when');
}
// "since" shows where counting began later than the period did
for (const [since, want, what] of [
  [at(22), 'GOOSE since midnight | GOOSE | GOOSE since 22 December 2026 | GOOSE since 22 December 2026', 'in this week, before today'],
  [at(25, 0), 'GOOSE since midnight | GOOSE | GOOSE since 25 December 2026 | GOOSE since 25 December 2026', 'at midnight today'],
  [at(25, 0) + 1, Array(4).fill('GOOSE since 25 December 2026').join(' | '), 'a second after midnight'],
  [at(19, 0), 'GOOSE since midnight | GOOSE | GOOSE | GOOSE since 19 December 2026', 'at the start of the week'],
  [new Date(2025, 2, 3, 9).getTime() / 1000, 'GOOSE since midnight | GOOSE | GOOSE | GOOSE since 3 March 2025', 'last year'],
]) {
  const w = await wallet([], true, keptFrom(since, sums('1')));
  same(w.under(), want, `counting began ${what}`);
}
// without totals, or with ones that are not whole, the list is summed as before
for (const [k, what] of [
  [undefined, 'none'], [null, 'null'], [{}, 'empty'], [{ ...NOTHING, since: 0 }, 'no since'],
  [{ ...NOTHING, all: undefined }, 'a period missing'], [{ ...NOTHING, week: { mining: '1', pool: '1' } }, 'a sum missing'],
]) {
  const w = await wallet([line('payout', '1.5'), line('vault', '2')], true, k);
  same(w.mine(), '+1.5000 +1.5000 +1.5000 +1.5000', `totals ${what}: the list`);
  same(await w.today(), '+3.50', `totals ${what}: Earned today from the list`);
  same(w.under(), UNDER, `totals ${what}: no since`);
}
{
  const w = await wallet([line('payout', '1')], true, keptFrom(at(1), sums('9')));
  await w.keep(undefined);
  same(w.mine(), '+1.0000 +1.0000 +1.0000 +1.0000', 'totals that stop coming are not kept');
}
// the sentence under the totals, with where the chain is read from
for (const [source, end] of [['reported by the pool', ', reported by the pool.'], ['your node', ', from your node.'], ['', '.']]) {
  const w = await wallet([], true, NOTHING);
  await w.tab('wallet');
  w.say['wallet.balance'].source = source;
  await w.block();
  await w.tab('mine');
  same(w.source(), 'What mining and the goose pool paid this wallet' + end, 'the sentence under the totals');
}
// another wallet: nothing of the one before stays, neither before its own answer nor when a late answer of the old one comes
{
  const OTHER = 'goose1' + 'z'.repeat(39);
  const w = await wallet([line('payout', '5')], true, keptFrom(at(1), sums('100', '20', '3')));
  await w.come(line('payout', '1'));
  await w.lock();
  w.hold();
  await w.open(OTHER, [line('payout', '2')], keptFrom(at(22), sums('7')));
  same(w.mine(), NONE, 'before the new wallet\'s list is in, nothing of the old one');
  same(w.under(), UNDER, 'nor its since');
  same(w.session(), NO_PAY, 'nor its session');
  await w.release(0);
  same(w.mine(), '+7.0000 +7.0000 +7.0000 +7.0000', 'then the new wallet\'s totals');
}
{
  const w = await wallet([line('payout', '5')], true, keptFrom(at(1), sums('100')));
  w.hold();
  await w.block();   // asked, not answered
  await w.lock();
  await w.open('goose1' + 'z'.repeat(39), [], keptFrom(at(22), sums('7')));
  await w.release(0);   // the old wallet's answer comes late
  same(w.mine(), NONE, 'a late answer of the wallet before is dropped');
  await w.release(1);   // asked at once, though the old one was still on its way
  same(w.mine(), '+7.0000 +7.0000 +7.0000 +7.0000', 'and the new wallet\'s own answer is shown');
  same(await w.today(), '+7.00', 'also in Earned today');
}
{
  const w = await wallet([line('payout', '5')], true, keptFrom(at(1), sums('100')));
  w.hold();
  await w.block();
  await w.lock();
  await w.release(0);   // the old wallet's answer comes while the wallet is locked
  await w.open('goose1' + 'z'.repeat(39), [], NOTHING);
  same(w.mine(), NONE, 'an answer that came on the lock screen is dropped');
  same(w.under(), UNDER, 'with its since');
}
// amounts are added in the smallest unit: no rounding of fractions
{
  const w = await wallet([], true, keptFrom(at(1), sums('0.1', '0.2')));
  same(w.mine(), '+0.3000 +0.3000 +0.3000 +0.3000', 'fractions are added exactly');
}

// a payout's name, the Mined filter and how a block's lines are drawn
{
  const w = await wallet([]);
  await w.come(line('payout', '0.5'));
  check(w.toasts().some((t) => t.startsWith('RandomX pool payout')), `one payout's toast has its name (${w.toasts()})`);
  await w.come(line('payout', '0.25'));
  check(w.toasts().some((t) => t.startsWith('2 RandomX pool payouts')), `two are counted by that name (${w.toasts()})`);
}
{
  const w = await wallet([line('payout', '1'), line('mined', '2'), line('pool', '3'), line('vault', '4'), payment('a', '5'),
    line('sent', '6', at(25), { other: FROM, id: '9'.repeat(64) })]);
  await w.tab('wallet');
  await w.click(w.$$('[data-act="activity"]')[0]);
  await w.click(w.$$('[data-act="act-filter"][data-f="mined"]')[0]);
  const rows = w.$$('#act-rows b').map((b) => b.textContent);
  same(rows.join(', '), 'RandomX pool payout, Mined a block', 'the Mined filter shows payouts and mined blocks, nothing else');
}
{
  const names = (w) => w.$$('#w-feed b').map((b) => b.textContent).join(', ');
  const block = (...of) => of.map((l) => ({ ...l, height: 500, status: 'in block 500' }));
  for (const [lines, want, what] of [
    [block(line('payout', '1'), line('pool', '2')), 'Block payouts', 'a payout and a goose pool payout of one block are one line'],
    [block(line('payout', '1'), line('mined', '2')), 'Block payouts', 'so are a payout and a mined block'],
    [block(line('payout', '1'), line('received', '2')), 'RandomX pool payout, Received', 'a payment without a sender is not one of a payout\'s'],
  ]) {
    const w = await wallet(lines);
    await w.tab('wallet');
    same(names(w), want, what);
  }
  const w = await wallet([line('payout', '1'), line('payout', '1'), line('payout', '1'), line('payout', '1')]);
  await w.tab('wallet');
  same(names(w), 'Mining payouts', 'payouts of blocks in a row are one line');
}

// the new words are in every language pack, the date too (the engine of ui/lang with each pack)
{
  const LANG = join(UI, 'lang');
  const packs = readFileSync(join(LANG, 'index.js'), 'utf8').match(/(?<=GOOSE_I18N\.have\(')[^']+/g);
  const base = 'What mining and the goose pool paid this wallet';
  for (const code of packs) {
    const el = { classList: { add() {}, remove() {} }, nodeType: 1, closest: () => null, matches: () => false, getAttribute: () => null };
    const g = { document: { currentScript: null, documentElement: el, body: el, createTreeWalker: () => ({ nextNode: () => null }) }, setTimeout: () => 0, MutationObserver: class { observe() {} }, NodeFilter: {} };
    g.window = g; createContext(g);
    for (const f of ['i18n.js', code + '.js']) runInContext(readFileSync(join(LANG, f), 'utf8'), g);
    g.GOOSE_I18N.use(code);
    for (const s of [base, base + '.', base + ', from your node.', base + ', reported by the pool.']) check(g.GOOSE_I18N.word(s) != null, `${code}: no words for: ${s}`);
    const d = g.GOOSE_I18N.word('GOOSE since 22 December 2026');
    check(d != null && d.includes('22') && d.includes('2026') && !/since|December/.test(d), `${code}: the date under a total: ${d}`);
  }
}

// past midnight, with no new answer, the totals of the day before are not shown: the list is summed
{
  const w = await wallet([line('payout', '1')], true, keptFrom(at(1), sums('10'), sums('20'), sums('30')));
  const then = NOW;
  NOW = new Date(2026, 11, 26, 0, 1).getTime();
  w.fail(true);
  await w.block();
  same(w.mine(), '+0.0000 +0.0000 +1.0000 +1.0000', 'after midnight, no answer: the list');
  same(await w.today(), '+0.00', 'after midnight, no answer: Earned today');
  w.fail(false);
  await w.keep(keptFrom(at(1), sums('2'), sums('22'), sums('32')));
  same(w.mine(), '+2.0000 +2.0000 +22.0000 +32.0000', 'the answer after midnight is shown');
  same(await w.today(), '+2.00', 'also in Earned today');
  NOW = then;
}

console.log(`payouts: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);