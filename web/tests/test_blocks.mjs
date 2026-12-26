// What the wallet says about blocks this PC found: the whole app (ui/app.js) in a tiny page, with a made-up window.goose.
// Mining alone it is this wallet's block; mining for a pool it is the pool's, and no reward is promised.   sh web/tests/run.sh
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import vm, { runInContext } from 'node:vm';
import { SCRIPTS, UI, page } from './dom.mjs';

let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const same = (got, want, what) => check(got === want, `${what}: ${got}, not ${want}`);

const ONE = 'This PC found a block for the pool';
const MORE = 'This PC found {*} blocks for the pool';
const RULE = 'If a block stays in the chain, the pool’s miners share its reward.';
const TILE = 'found by this PC for the pool';
const SOON = 'The reward is on its way to your wallet.';

// the wallet, open and mining, with `found` blocks counted already (null: the miner has not answered yet); count(n) is the miner's next news
async function wallet(mode, toasts, found = 0) {
  const subs = {};
  const status = { on: true, threads: 2, max_threads: 4, hashrate: 900, mode, pool: mode === 'pool' ? 'the pool' : null, shares: 5, blocks: found, state: 'mining' };
  const say = {
    'app.info': { edition: mode === 'pool' ? 'mini' : 'full', version: 'test', net: 'goosecoin-3-test', wallet: 'open', protected: true, passphrase: false, address: 'goose1' + 'p'.repeat(39), links: {} },
    'mining.status': status,
    'wallet.balance': { balance_goose: '50', held_goose: '0', dripping_goose: '0', nonce: 0, height: 100, source: 'reported by the pool' },
    'wallet.activity': { items: [] },
    'pool.stats': { hashrate: 9000, miners: 2, miners_all_time: 3, window_shares: 40, shares: { day: 50 }, blocks: { day: 6, all: 70 }, list: [] },
    'settings.get': { threads: 2, max_threads: 4, mining_toasts: toasts, pool_url: mode === 'pool' ? 'https://pool.test' : '' },
    'chain.status': { height: 100, synced: true, peers: null, source: 'the pool', block_seconds: 30, tip_time: 1798000000 },
  };
  const goose = { on: (ev, fn) => (subs[ev] ||= []).push(fn), call: async (name) => { if (name === 'mining.status' && found == null) throw new Error('no answer yet'); return JSON.parse(JSON.stringify(say[name] || {})); } };
  const p = page('#mine', { goose, performance: { now: () => 0 }, setTimeout: () => 0 });   // no wait ends, so a toast stays
  for (const f of SCRIPTS) {
    if (f === 'app.js') runInContext('GOOSE_RAID.createRaid = () => new Proxy({}, { get: () => () => [0, 0] })', p.window);   // the campus is not drawn
    p.run(f);
  }
  await p.settle();
  const text = (k) => p.document.querySelector(`[data-b="${k}"]`)?.textContent;
  return {
    count: async (blocks) => { status.blocks = blocks; subs.mining.forEach((fn) => fn({ ...status })); await p.settle(); },
    tile: () => text('m-bl') + ' ' + text('m-bl-d'),
    toasts: () => p.document.querySelectorAll('.toast').map((t) => t.textContent),
  };
}

// mining for a pool, toasts on
{
  const w = await wallet('pool', true);
  same(w.tile(), '0 ' + TILE, 'the tile in pool mode');
  same(w.toasts().join('|'), '', 'no toast before a block');
  await w.count(1);
  same(w.tile(), '1 ' + TILE, 'the tile after a block');
  same(w.toasts().join('|'), ONE + RULE, 'the toast of one block for the pool');
  await w.count(3);
  same(w.toasts().join('|'), MORE.replace('{*}', '3') + RULE, 'more blocks while it shows are one toast');
}
// mining for a pool, toasts off; blocks counted before the screens opened are no news
{
  const off = await wallet('pool', false);
  await off.count(1);
  same(off.tile(), '1 ' + TILE, 'the tile counts with toasts off too');
  same(off.toasts().join('|'), '', 'no toast while mining toasts are off');
  const old = await wallet('pool', true, 2);
  same(old.tile(), '2 ' + TILE, 'the tile at the start');
  same(old.toasts().join('|'), '', 'no toast for blocks found before');
}
// nothing is said of the mode before the miner answers
same((await wallet('pool', true, null)).tile(), '… ', 'the tile before the miner answers');
// mining alone keeps its words
for (const toasts of [true, false]) {
  const w = await wallet('alone', toasts);
  same(w.tile(), '0 found alone, this session', 'the tile when mining alone');
  await w.count(1);
  same(w.tile(), '1 found alone, this session', 'the tile after a block alone');
  same(w.toasts().join('|'), toasts ? 'You found a block' + SOON : '', `the toast alone, mining toasts ${toasts ? 'on' : 'off'}`);
}
// every pack has its own words for the new lines, with the number in its place
const packs = readFileSync(join(UI, 'lang', 'index.js'), 'utf8').match(/(?<=GOOSE_I18N\.have\(')[^']+/g);
check(packs.length >= 10, 'the list of packs');
for (const code of packs) {
  const el = { classList: { add() {}, remove() {} }, nodeType: 1, closest: () => null, matches: () => false, getAttribute: () => null };
  const w = { document: { currentScript: null, documentElement: el, body: el, createTreeWalker: () => ({ nextNode: () => null }) }, setTimeout: () => 0, MutationObserver: class { observe() {} }, NodeFilter: {} };
  w.window = w; vm.createContext(w);
  for (const f of ['i18n.js', code + '.js']) vm.runInContext(readFileSync(join(UI, 'lang', f), 'utf8'), w);
  w.GOOSE_I18N.use(code);
  for (const s of [ONE, MORE.replace('{*}', '12'), RULE, TILE]) {
    const v = w.GOOSE_I18N.word(s);
    check(v != null && v !== s && (!s.includes('12') || v.includes('12')), `${code}: ${s} -> ${v}`);
  }
}

console.log(`blocks found: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
