// The Explorer's screens (ui/explorer.js, which the desktop wallet, the web wallet and the website share) drawn in a tiny
// page: first by themselves, with made-up answers and hostile text, then inside the whole wallet over its made-up one (ui/dev).
//
//   sh web/tests/run.sh
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { runInContext } from 'node:vm';
import { page, UI } from './dom.mjs';
import * as W from '../src/wallet-core.js';

let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const g1 = (n) => W.encodeAddress(new Uint8Array(32).fill(n)), id = (n) => n.toString(16).padStart(2, '0').repeat(32);
const ME = g1(2), OTHER = g1(3), EVIL = '<img src=x onerror=alert(1)>"\'';

// ---- explorer.js alone, with the helpers a page without a wallet has: `answer(name, args)` is the backend, `server(what,
// args)` the explorer server behind explorer.read (none: off). `calls` are those of the node, `asked` those of the server
function explorer(answer, more = {}, server = null) {
  const p = page(), calls = [], asked = [], timers = new Map();
  p.run('base.js'); p.run('vendor', 'qrcode.js'); p.run('qr.js'); p.run('art.js'); p.run('chart.js'); p.run('proof.js'); p.run('explorer-more.js'); p.run('explorer.js');
  p.window.call = (name, { ...args } = {}) => { if (name === 'explorer.read') { const { what, ...a } = args; asked.push([what, a]); return Promise.resolve().then(() => (server ? server(what, a) : { off: true })); }
    calls.push([name, args]); return Promise.resolve().then(() => answer(name, args)); };
  p.window.more = { every: (fn, ms) => timers.set(ms, fn), ...more };
  const X = runInContext(`(() => {
    return GOOSE_EXPLORER({ ...GOOSE_BASE, call, head: () => '', every() {}, copyText() {}, top() {}, me: () => null, book: () => '', devShare: () => false, tip: () => 100,
      source: () => ({ line: 'The chain.', from: 'The node', sub: '', secs: 30 }), ...more }); })()`, p.window);
  const box = p.document.querySelector('#root'), seen = () => box.textContent.replace(/\s+/g, ' ');
  const go = async (path) => { box.innerHTML = X.view(path.split('/')); X.wire(false); await p.settle(4); return seen(); };
  return { X, p, box, go, seen, calls, asked, refresh: () => timers.get(300000)(), $: (s) => box.querySelector(s), $$: (s) => box.querySelectorAll(s) };
}
const send = (n, from, to, amount = '1.5', height = 40) => ({ id: id(n), kind: 'send', from, to, amount_goose: amount, fee_goose: '0.01', height, block: id(200), time: 1700000000, confirmations: 3 });
const holds = (o = {}) => ({ address: ME, name: null, balance_goose: '12.5', locked_goose: '3.25', sends_made: 4, height: 100, history: true, sends: [], next_before: null, ...o });
const on = (d) => (name, a) => { if (name !== 'chain.address') throw new Error('not asked for'); return a.before === 1 ? { ...d, sends: [], next_before: null } : d; };

{ // what an address holds, and its sends
  const e = explorer(on(holds({ sends: [send(1, OTHER, ME), send(2, ME, OTHER, '2'), send(3, OTHER, ME, '0.00099999'), send(4, OTHER, ME, '0.001'), send(5, OTHER, ME, '0.00000001')], next_before: 40 })));
  const t = await e.go('address/' + ME);
  check(t.includes(ME) && e.$('[data-act="ex-copy"]').dataset.copy === ME && !!e.$('svg.qr'), 'the whole address, with a copy button and a QR code');
  check(e.$('#ex-a-proof #pf-ask') && e.$('#ex-a-proof .addr').textContent === ME, '"Ask for proof" is on the page, for this address');
  check(t.includes('Anyone can look up any address, so the coins here don’t show who owns them.'), 'it says that the coins show no owner');
  check(/Can be spent ?12\.50 GOOSE/.test(t) && /Locked ?3\.25 GOOSE/.test(t) && /Sends made ?4/.test(t) && t.includes('Block 100'), 'what can be spent, and what is locked apart from it: ' + t.slice(0, 400));
  check(t.includes('Mining and science payouts aren’t listed yet, so these lines don’t add up to the balance.'), 'it says what is not listed');
  const rows = e.$$('#ex-a-sends tr.click');
  check(rows.length === 3 && rows.map((r) => r.querySelector('.chip').textContent).join() === 'in,out,in', 'three sends show, in or out');
  check(rows.map((r) => r.querySelector('.fee').textContent).join() === ',0.01,', 'the fee only where the address paid it');
  check(rows[0].dataset.to === 'explorer/tx/' + id(1) && !!rows[0].querySelector(`a[href="#explorer/tx/${id(1)}"]`) && !!rows[0].querySelector('a[href="#explorer/block/40"]'), 'a send leads to its page and its block');
  check(t.includes('2 tiny sends in, each under 0.001 GOOSE.'), 'the tiny ones are one line');
  e.X.acts['ex-tiny'](); check(e.$$('#ex-a-sends tr.click').length === 5 && e.$('[data-act="ex-tiny"]').textContent === 'Hide' && e.p.document.activeElement === e.$('[data-act="ex-tiny"]'), 'the line opens, and keeps the keyboard');
  e.X.acts['ex-tiny'](); check(e.$$('#ex-a-sends tr.click').length === 3, 'and closes');
  check(e.$('#ex-a-pg').innerHTML.includes(`href="#explorer/address/${ME}/40"`), 'Older leads on');
  check(!e.$$('.chip').some((c) => c.textContent === 'you'), 'no wallet, no "you"');
  await e.go('address/' + ME + '/40');
  check(e.calls.at(-1)[1].before === 40 && e.seen().includes('Sends before block 40') && e.$('#ex-a-pg').innerHTML.includes(`href="#explorer/address/${ME}"`), 'the older page, with a way back to the newest');
}
{ // the balance shows while the sends are still being read, and stays on the next page
  let give; const wait = new Promise((r) => { give = r; });
  const e = explorer((n, a) => (a.before === 1 ? holds() : wait));
  let t = await e.go('address/' + ME);
  check(t.includes('12.50 GOOSE') && t.includes('Reading its sends…'), 'the balance first');
  give(holds({ sends: [send(1, OTHER, ME)] })); await e.p.settle(4);
  check(!e.seen().includes('Reading') && e.$$('#ex-a-sends tr.click').length === 1, 'then the sends');
  const asked = e.calls.length; box: { e.box.innerHTML = e.X.view(['address', ME, '40']); e.X.wire(false); }
  check(e.seen().includes('12.50 GOOSE') && e.seen().includes('Reading its sends…') && e.calls.length === asked + 1, 'another page keeps the balance and asks once');
}
{ // the other states
  let t = await explorer(() => new Promise(() => {})).go('address/' + ME); check(t.includes('Reading the address…'), 'loading');
  const down = explorer(() => { throw new Error('the node did not answer: ' + EVIL); }); t = await down.go('address/' + ME);
  check(t.includes('The address could not be read.') && t.includes(EVIL) && !down.box.querySelector('img') && !!down.$('[data-act="ex-again"]'), 'an error, in words and as text');
  const half = explorer((n, a) => { if (a.before === 1) return holds(); throw new Error('busy'); }); t = await half.go('address/' + ME);
  check(t.includes('12.50 GOOSE') && t.includes('The sends could not be read. busy') && !t.includes('Reading'), 'a balance whose sends could not be read');
  t = await explorer(on(holds({ balance_goose: '0', locked_goose: '0', sends_made: 0 }))).go('address/' + ME);
  check(t.includes('This address has never been used.') && !t.includes('Can be spent'), 'never used');
  const old = explorer(on(holds({ history: false }))); t = await old.go('address/' + ME);
  check(t.includes('This history needs a newer server.') && t.includes('12.50 GOOSE'), 'an older node: no history, the balance shows');
  t = await explorer(on(holds())).go('address/' + ME); check(t.includes('No sends.') && !t.includes('never been used'), 'coins but no sends');
  for (const p of ['address/goose1xx', 'address', 'address/' + EVIL, 'address/' + ME.toUpperCase()]) { const e = explorer(on(holds())); t = await e.go(p); check(t.includes('That is not an address.') && e.calls.length === 0 && !e.box.querySelector('img'), 'not an address: ' + p.slice(0, 30)); }
  for (const [name, says] of [['burn', 'The burn address'], ['pool', 'The goose pool'], ['vault', 'The science vault'], ['dev', 'The dev wallet']]) { t = await explorer(on(holds({ name, balance_goose: '0', locked_goose: '0', sends_made: 0 }))).go('address/' + ME); check(t.includes(says) && !t.includes('never been used'), 'the name ' + name); }
}
{ // the open wallet's own words come from its helpers only; nothing a backend says is taken as HTML
  const e = explorer(on(holds({ name: EVIL, balance_goose: EVIL, locked_goose: EVIL, sends_made: 4, height: EVIL, next_before: EVIL, sends: [{ ...send(1, EVIL, EVIL, EVIL), fee_goose: EVIL, height: EVIL, time: EVIL, id: EVIL }, null, 5, send(2, ME, EVIL)] })), { me: () => ME, book: (a) => (a === ME ? EVIL : '') });
  const t = await e.go('address/' + ME);
  check(!e.box.querySelector('img') && t.includes('you') && t.includes(EVIL) && e.$$('#ex-a-sends tr.click').length === 2, 'hostile answers and a hostile name stay text');
  check(e.calls.every(([n, a]) => n === 'chain.address' && a.addr === ME && Object.keys(a).every((k) => k === 'addr' || k === 'before')), 'only the address is asked for');
}
{ // a send in full: where its fee goes, by the rules' own sum (goose-rules fee_parts), and its place in the block
  const tx = (o) => (n) => { if (n !== 'chain.tx') throw new Error('not asked for'); return { ...send(1, OTHER, ME), status: 'mined', place: 2, tx_count: 5, ...o }; };
  const e = explorer(tx()); let t = await e.go('tx/' + id(1));
  check(/Fee burned \(30%\) ?0\.003 GOOSE/.test(t) && /Fee to the goose pool \(70%\) ?0\.007 GOOSE/.test(t) && !t.includes('dev wallet') && /Total from the sender ?1\.51 GOOSE/.test(t), 'the fee is split 30 and 70');
  check(/Place in the block ?2 of 5/.test(t), 'its place in the block');
  t = await explorer(tx({ fee_goose: '0.00000017' }), { devShare: () => true }).go('tx/' + id(1));
  check(/burned \(30%\) ?0\.00000005/.test(t) && /dev wallet \(30%\) ?0\.00000005/.test(t) && /goose pool \(40%\) ?0\.00000007/.test(t), 'with a dev share, and rounded as the rules round');
  t = await explorer(tx({ kind: 'admin', from: null, to: null })).go('tx/' + id(1)); check(t.includes('Chain entry') && !t.includes('your wallet'), 'an entry of the chain\'s own is not from a wallet that isn\'t there');
  t = await explorer(tx({ fee_goose: EVIL })).go('tx/' + id(1)); check(!t.includes('Fee burned') && !t.includes('Total from'), 'no sum from a fee that is no number');
}
{ // a block: who shares the miners' part
  const block = (o) => () => ({ id: id(200), height: 40, time: 1700000000, miner: OTHER, tx_count: 0, prev: id(199), confirmations: 3, size_bytes: 900, txs: [], split: [], ...o });
  const rows = (e) => e.$$('#ex-b-split tr').slice(1).map((r) => r.children.map((c) => c.textContent).join(' '));
  let e = explorer(block()); await e.go('block/40'); check(!e.$('#ex-b-pc').hidden && rows(e).join().endsWith(' 100.00%') && rows(e).length === 1, 'no split: all of it is the miner\'s');
  e = explorer(block({ split: [{ address: ME, weight: 1 }, { address: OTHER, weight: 99999 }, { address: g1(4), weight: 300000 }] })); let t = await e.go('block/40');
  check(rows(e).map((r) => r.split(' ')[1]).join() === '75.00%,25.00%,<0.01%' && !!e.$(`#ex-b-split a[href="#explorer/address/${ME}"]`), 'a split, the largest part first: ' + rows(e));
  check(t.includes('The miners get 20% of a block’s reward. The block itself says who shares it.'), 'what is shared');
  e = explorer(block({ split: Array.from({ length: 30 }, (_, i) => ({ address: g1(i + 1), weight: 5 })) })); t = await e.go('block/40');
  check(e.$$('#ex-b-split details tr').length === 6 && t.includes('Show 5 more'), 'a long split is folded after 25');
  e = explorer(block({ miner: null, height: 0 })); await e.go('block/0'); check(e.$('#ex-b-pc').hidden, 'the first block pays no one');
  e = explorer(block({ miner: EVIL, split: [{ address: EVIL, weight: 1 }, null, { address: ME, weight: EVIL }] })); await e.go('block/40'); check(!e.box.querySelector('img'), 'hostile members stay text');
}

// ---- explorer-more.js: the same pages with an explorer server, over its own answers (vectors/explorer.json)
const REAL = JSON.parse(readFileSync(join(UI, '..', '..', '..', '..', 'web', 'tests', 'vectors', 'explorer.json'), 'utf8')), A = REAL.address.addr, OWN = (n) => { const a = new Uint8Array(32); a[31] = n; return W.encodeAddress(a); };
const blockId = h => REAL.blocks.blocks.find(b => Number(b.height) === h)?.id ?? id(h % 250);
const real = (more = {}) => (what, a) => { const k = what === 'history' && a.kind !== 'all' ? 'history-' + a.kind : what === 'days' && a.addr ? 'days-address' : what;
  const v = k in more ? more[k] : what === 'block' ? { height: String(a.height), id: blockId(a.height) } : REAL[k]; return typeof v === 'function' ? v(a) : structuredClone(v); };
const its = (o = {}) => (n, a) => n === 'chain.block' ? { id: blockId(a.height), height: a.height }
  : on(holds({ address: A, balance_goose: '56.9783041', locked_goose: '432.63174088', height: 36000, sends: [send(1, OTHER, A)], ...o }))(n, a);
const OTHER_CHAIN = { overview: { ...REAL.overview, id: id(9) }, block: a => ({ height: String(a.height), id: id(9) }) };
const at36 = { tip: () => 36000 }, holdsOnly = e => e.calls.filter(([n]) => n === 'chain.address').every(([, a]) => a.before === 1);
const cells = (e, sel) => e.$$(sel + ' tbody tr').map((r) => r.children.map((c) => c.textContent.replace(/\s+/g, ' ').trim()).join(' | ').trim());
{ // an address: its totals, its lines and its balance over time
  const e = explorer(its(), { ...at36, me: () => A, book: a => a === A ? 'my contact' : '',
    source: () => ({ line: 'The chain.', from: 'Your node', sub: '', secs: 30 }) }, real()), t = await e.go('address/' + A);
  check(t.includes('my contact') && t.includes('Your node') && JSON.stringify(e.asked) === JSON.stringify([
    ['overview', {}], ['address', { addr: A }], ['waiting', { addr: A }], ['days', { addr: A }], ['history', { addr: A, kind: 'all' }],
  ]), 'with its own node, looking up the wallet address sends that address and keeps the contact label on screen');
  for (const want of ['Can be spent56.9783041 GOOSE', 'Locked432.63174088 GOOSE', 'Received676.88712229 GOOSE in 430 sends', 'Sent3,543.36249005 GOOSE in 580 sends', 'Fees paid5.80029189 GOOSE', 'Mined275.79975644 GOOSE in 5,371 blocks', 'Earned from science3,086.08594819 GOOSE 2,653.45420731 unlocked so far',
    'First coins came frommining', 'First seen11 Dec 2026 UTC, block 1', 'Last active24 Dec 2026 UTC, block 36,000', 'which has read every block up to 36,000. What the address holds is the node’s word.']) check(t.includes(want), 'the address says: ' + want);
  check(!t.includes('aren’t listed yet') && holdsOnly(e), 'nothing is missing, and no node history scan');
  const l = cells(e, '#ex-a-sends');
  check(l.length === 8 && /^out \| waiting \| to goose1h8w24s…nqa3ymmj \| −1\.23456789 \| 0\.01000044$/.test(l[0]), 'its waiting send is on top, and no one else\'s: ' + l[0]);
  check(l[1] === 'unlocked | 24 Dec 2026 | science pay unlocked that day | +34.87383542 |' && /^mined \| \S.* ago \| block 36,000 \| \+0\.01639084 \|$/.test(l[2]), 'an unlocked day and a mined block: ' + l.slice(1, 3));
  check(/^out \| .* ago \| to goose1qqqqqq…qqrtyvk7 \| −0\.03833057 \| 0\.01000097$/.test(l[6]) && /^in \| .* ago \| from goose1rclulz…pq5sa5tr \| \+0\.71868283 \|$/.test(l[7]), 'sends, the fee only where the address paid it: ' + l.slice(6));
  check(e.$$('#ex-m-kinds a').map((a) => a.textContent + ' ' + a.getAttribute('href').slice(-6)).join() === `All ${A.slice(-6)},Received ${A.slice(-3)}/in,Sent ${A.slice(-2)}/out,Mined /mined,Science cience` && e.$('#ex-m-kinds [aria-current]').textContent === 'All', 'the filters');
  check(!!e.$('#ex-m-bal .chart-line') && t.includes('Balance at the end of each day (UTC)') && t.includes('56.9783041 GOOSE24 Dec 2026'.slice(0, 16)), 'the balance over time');
  check(e.$('#ex-a-pg').innerHTML.includes(`href="#explorer/address/${A}/all/37641060352"`) && !!e.$('#ex-a-proof #pf-ask'), 'Older leads on, and Ask for proof is there');
  // another page of it: only its lines are new
  await e.go('address/' + A + '/all/37641060352');
  check(e.asked.at(-1)[1].before === '37641060352' && !e.seen().includes('waiting') && e.$('#ex-a-pg a').getAttribute('href') === '#explorer/address/' + A, 'an older page: no waiting sends, and a way to the newest');
  e.box.innerHTML = e.X.view(['address', A, 'mined']); e.X.wire(false); check(e.seen().includes('Reading its history…') && e.seen().includes('in 5,371 blocks'), 'a filter keeps the totals on show'); await e.p.settle(4);
  check(cells(e, '#ex-a-sends')[0] === 'mined | 16 Dec 2026 | 423 blocks | +24.54594879 |' && e.$('#ex-m-kinds [aria-current]').textContent === 'Mined', 'mined days: ' + cells(e, '#ex-a-sends'));
  await e.go('address/' + A + '/science');
  check(cells(e, '#ex-a-sends').slice(2).map((r) => r.replace(/\| [^|]* ago/, '| x')).join() === 'science | x | from the science vault, starts locked | 127.34885486 |,science | x | from the goose pool, starts locked | 195.652196 |', 'science grants move no balance: ' + cells(e, '#ex-a-sends').slice(2));
}
{ // the other kinds of address
  const R = REAL['address-receiver'], V = REAL['address-vault'];
  let e = explorer(its({ balance_goose: '3048.01499871' }), at36, real({ address: { ...R, blocks_mined: '1' }, history: { ...REAL.history, lines: [], next: null }, waiting: { height: '1', sends: [] }, 'days-address': { height: '1', days: [] } })), t = await e.go('address/' + R.addr);
  check(t.includes('First coins came froma send from goose1lqptgy…ksuyh2j6') && !!e.$(`#ex-m-tot a[href="#explorer/tx/${R.first_from.id}"]`) && t.includes('in 1 blockFees') && t.includes('Nothing here.') && e.$('#ex-m-bal').hidden, 'where its first coins came from; no lines, no chart');
  e = explorer(its({ name: 'vault', balance_goose: '3121.34343607' }), at36, real({ address: V, history: REAL['history-vault'], waiting: { height: '1', sends: [] } })); t = await e.go('address/' + V.addr);
  check(t.includes('It holds') && !/Mined|Received/.test(e.$('#ex-m-tot').textContent) && e.$('#ex-m-tot').textContent.includes('First seen') && e.$$('#ex-m-kinds a').length === 2 && cells(e, '#ex-a-sends')[1] === 'paid out | 23 Dec 2026 | paid to people that day | −3,241.15037404 |', 'the vault: ' + cells(e, '#ex-a-sends'));
  const none = { balance_goose: '0', locked_goose: '0', sends_made: 0 }, zero = Object.fromEntries(['balance', 'received', 'sent', 'fees', 'mined', 'unlocked'].map((k) => [k, '0']));
  t = await explorer(its(none), at36, real({ waiting: { height: '36000', sends: REAL.waiting.sends.slice(0, 1) } })).go('address/' + A); check(t.includes('never been used') && !t.includes('Received'), 'never used, whatever waits for others');
  e = explorer(its(none), at36, real({ address: { ...REAL.address, ...zero, first: null, last: null, first_from: null }, history: { ...REAL.history, lines: [], next: null }, 'days-address': { ...REAL['days-address'], days: [] } })); t = await e.go('address/' + A); check(!t.includes('never been used') && cells(e, '#ex-a-sends')[0].startsWith('out | waiting'), 'a send that waits names it');
  let tip = 100, has = none; e = explorer((n, a) => holds({ ...has, height: tip, sends: a.before === 1 || has === none ? [] : [send(1, OTHER, ME)] }), { tip: () => tip }); await e.go('address/' + ME); const n = e.calls.length;
  e.X.tick(); await e.p.settle(4); check(e.calls.length === n, 'not asked again while the chain stands'); has = {}; tip++; e.X.tick(); await e.p.settle(4); check(!e.seen().includes('never been used') && e.seen().includes('12.50 GOOSE'), 'at a new block it is read again');
}
{ // a server that is off, down, behind or wrong: the node's own list, and why
  const node = (t, e, what) => check(t.includes('Only sends are listed. Mining and science payouts aren’t listed yet') && e.$$('#ex-a-sends tr.click').length === 1 && t.includes('Newest sends') && !t.includes('Earned from science') && t.includes('56.9783041 GOOSE') && !e.$('#ex-m-kinds a'), 'the node\'s own list: ' + what);
  let e = explorer(its(), at36), t = await e.go('address/' + A); node(t, e, 'off'); check(!t.includes('explorer server') && e.asked.length === 1, 'no server: no word of one');
  e = explorer(its(), at36, () => { throw new Error('the explorer server did not answer: ' + EVIL); }); t = await e.go('address/' + A); node(t, e, 'down');
  check(t.includes('The explorer server could not be read (the explorer server did not answer: ' + EVIL) && !e.box.querySelector('img'), 'down, in words');
  e = explorer(its(), { tip: () => 36011 }, real()); t = await e.go('address/' + A); node(t, e, 'behind'); check(t.includes('The explorer server is 11 blocks behind the chain. So only what the node itself can list is here.'), 'behind, in words');
  t = await explorer(its(), { tip: () => 36010 }, real()).go('address/' + A); check(t.includes('Earned from science'), 'a few blocks behind is fine');
  for (const wrong of [{ mined: '27579975645' }, { balance: '5697830411', received: '67688712230' }, { fees: EVIL }]) { e = explorer(its(), at36, real({ address: { ...REAL.address, ...wrong } })); t = await e.go('address/' + A); node(t, e, JSON.stringify(wrong)); check(t.includes('The explorer server’s totals don’t fit what the node says.'), 'wrong, in words'); }
  e = explorer(its(), { tip: () => 35989 }, real()); t = await e.go('address/' + A); node(t, e, 'ahead'); check(t.includes('The explorer server is 11 blocks ahead of the node. So only'), 'ahead, in words');
  let old = true; e = explorer((n, a) => { const v = its()(n, a); if (n === 'chain.address' && old) { v.balance_goose = '1'; old = false; } return v; }, at36, real()); t = await e.go('address/' + A); check(t.includes('Earned from science') && holdsOnly(e), 'a block between the two answers: the balance is read once more');
  const D = REAL['days-address'], bent = (o) => explorer(its(), at36, real({ 'days-address': { ...D, ...o } })), last = [...D.days.slice(0, -1), { ...D.days.at(-1), balance: '1' }];
  e = bent({ days: last }); t = await e.go('address/' + A); check(!e.$('.chart') && t.includes('The explorer server’s daily balances don’t fit its totals. So they are not shown.') && t.includes('Earned from science'), 'days that end with another balance are not drawn');
  e = bent({ days: last, height: '35999' }); await e.go('address/' + A); check(!!e.$('.chart'), 'days read up to another block are no such sign');
  e = explorer(its(), at36, real()); await e.go('address/' + A + '/40'); check(e.asked.length > 3 && !e.asked.some(([w]) => w === 'history'), 'the node\'s page of sends needs no history');
  e = explorer(its(), at36, (w, a) => { if (w === 'history') throw new Error('too old'); return real()(w, a); }); await e.go('address/' + A + '/all/5'); check(e.$('#ex-a-pg a')?.getAttribute('href') === '#explorer/address/' + A, 'a page that is too old: a way to the first');
  // it went away while the page is on show: the node takes over
  let up = true; e = explorer(its(), at36, (w, a) => { if (!up) throw new Error('gone'); return real()(w, a); }); await e.go('address/' + A); up = false; e.X.acts['ex-again'](); await e.p.settle(4);
  check(e.seen().includes('The explorer server could not be read (gone).') && !e.seen().includes('Earned from science') && e.$$('#ex-a-sends tr.click').length === 1, 'gone meanwhile');
}
{ // a slow history leaves time to show the node's sends, without replacing newer history
  let finish;
  const delayed = (w, a) => w === 'history' && a.kind !== 'science' ? new Promise(resolve => { finish = () => resolve(real()(w, a)); }) : real()(w, a);
  const e = explorer(its(), at36, delayed);
  await e.go('address/' + A);
  await new Promise(resolve => setTimeout(resolve, 300));
  await e.p.settle(4);
  check(e.$('#ex-a-sh').textContent === 'Newest sends' && e.$$('#ex-a-sends tr.click').length === 1, 'slow history: show the node sends first');
  finish(); await e.p.settle(4);
  check(e.$('#ex-a-sh').textContent === 'History' && e.$$('#ex-a-sends tr.click').length > 1, 'slow history: replace the node sends');
  await e.go('address/' + A + '/mined');
  await e.go('address/' + A + '/science');
  const before = e.calls.length;
  finish(); await e.p.settle(4);
  check(cells(e, '#ex-a-sends').some(row => row.includes('from the science vault')) && !cells(e, '#ex-a-sends').some(row => row.startsWith('mined |')), 'late mined history leaves science history on screen');
  check(e.calls.length === before, 'abandoned history does not start a node sends scan');
}
{ // replies from a different address must not change the one on screen
  let balance, sends;
  const e = explorer((n, a) => a.addr !== A ? on(holds({ sends: [send(1, OTHER, ME)] }))(n, a)
    : new Promise(resolve => { if (a.before === 1) balance = resolve; else sends = resolve; }));
  await e.go('address/' + A + '/40'); await e.go('address/' + ME);
  balance(holds({ address: A, balance_goose: '42' })); await e.p.settle(4);
  check(e.$('#ex-a-bal').textContent.includes('12.50 GOOSE'), 'late node balance leaves the current address alone');
  sends(holds({ address: A, balance_goose: '99' })); await e.p.settle(4);
  check(e.$('#ex-a-bal').textContent.includes('12.50 GOOSE') && e.$$('#ex-a-sends tr.click').length === 1, 'late node sends leave the current address alone');
}
{ // On the same page, keep the newer balance when an earlier node read completes.
  let balance, scan, history;
  const off = explorer((n, a) => a.before === 1 ? new Promise(resolve => { balance = resolve; }) : holds());
  await off.go('address/' + ME);
  balance(holds({ balance_goose: '42' })); await off.p.settle(4);
  check(off.$('#ex-a-bal').textContent.includes('12.50 GOOSE'), 'late balance cannot replace the balance from completed node sends');
  const on = explorer((n, a) => n === 'chain.address' && !a.before ? new Promise(resolve => { scan = resolve; }) : its()(n, a),
    at36, (w, a) => w === 'history' ? new Promise(resolve => { history = () => resolve(real()(w, a)); }) : real()(w, a));
  await on.go('address/' + A); await new Promise(resolve => setTimeout(resolve, 250));
  history(); await on.p.settle(4);
  scan(holds({ address: A, height: 36000, balance_goose: '42' })); await on.p.settle(4);
  check(on.$('#ex-a-sh').textContent === 'History' && on.$('#ex-a-bal').textContent.includes('56.9783041 GOOSE'), 'late node scan cannot replace accepted server history and balance');
}
// the node's list of blocks for the overview and the block list: made up, but for the ids and miners the server names too
const chain = (tip = 36000) => (name, a) => { if (name === 'chain.block') return { id: blockId(a.height), height: a.height }; if (name !== 'chain.blocks') throw new Error('not asked for'); const top = a.before ? a.before - 1 : tip;
  return { blocks: Array.from({ length: a.count }, (_, i) => { const b = REAL.blocks.blocks.find((r) => +r.height === top - i); return { id: b ? b.id : id((top - i) % 250), height: top - i, time: 1798080000 - i * 30, miner: b ? b.miner : OTHER, tx_count: b ? +b.sends : 0 }; }), next_before: top - a.count + 1 }; };
{ // the overview: the numbers, the sends of 14 days, the newest blocks beside the newest sends
  let tip = 36000; const e = explorer(chain(), { tip: () => tip }, real()), t = await e.go('explorer'), stats = e.$$('#ex-stats .ex-stat').map((s) => s.textContent);
  const want = [/^Newest block.* ago/, /^Hash rate4H\/saverage of 23 Dec 2026$/, /^Sends35,937since the first block$/, /^Circulating53,321GOOSEof 10,000,000 that can ever be$/, /^Fees paid359\.38GOOSEby all sends$/, /^Burned25,493\.02GOOSEgone for good, 107\.81 of it from fees$/, /^Fees to the goose pool143\.75GOOSEit pays them out for GPU science$/, /^Holders70of 70 addresses ever used$/];
  check(stats.length === 8 && want.every((w, i) => w.test(stats[i].replace(/ (?=GOOSE|H\/s)/, ''))), 'the eight numbers: ' + stats);
  const burn = e.$('#ex-stats .ex-burn'), label = burn && burn.querySelector('.eyebrow'), mark = label && label.querySelector('.ex-drumstick'), css = readFileSync(join(UI, 'app.css'), 'utf8');
  check(!!mark && burn.children[0] === label && burn.children[1] === burn.querySelector('b') && ![...burn.children].some((c) => c.classList.contains('ex-drumstick')) && stats[5].startsWith('Burned25,493.02') && stats[5].includes('107.81 of it from fees'), 'burn totals match the fixture, with the drumstick in the Burned label and the amount right after it: ' + stats[5]);
  check(!!mark && mark.querySelector('ellipse') && mark.querySelector('path') && mark.querySelectorAll('circle').length === 2 && /\.ex-burn \.eyebrow\{display:flex;align-items:center;gap:4px\}/.test(css) && /\.ex-burn \.ex-drumstick\{display:block;flex:none;width:14px;height:14px/.test(css), 'the Burned mark is a drumstick in the label row, so the amount stays level with the card beside it');
  check(t.includes('The totals and the sends come from the explorer server, which has read every block up to 36,000. The blocks come from the node.') && e.$('.ex-bar').classList.contains('lead') && e.$('#ex-two').classList.contains('ex-two'), 'where they come from, the search box first');
  check(!!e.$('#ex-m-days .chart-bars') && e.$$('#ex-m-days tbody tr').length <= 14 && t.includes('The last bar is today so far.'), 'the sends of 14 days');
  check(e.$$('#ex-list tr.click').length === 10 && cells(e, '#ex-m-sends').length === 3 && /ago \| goose1mftry7…rs3mjl4x → goose1twp8v0…nssp48v8 \| 5\.60310723$/.test(cells(e, '#ex-m-sends')[0]) && !!e.$(`#ex-m-sends a[href="#explorer/tx/${REAL.sends.sends[0].id}"]`), 'the newest sends: ' + cells(e, '#ex-m-sends')[0]);
  // a new block: the numbers and the sends are read again, the days are not; a chart that has the keyboard is not drawn again
  const n = e.asked.length, plot = e.$('#ex-m-days .chart-p'); tip++; e.X.tick(); await e.p.settle(4); check(e.asked.slice(n).map(([w]) => w).join() === 'overview,sends', 'a new block: ' + e.asked.slice(n).map(([w]) => w));
  e.X.tick(); await e.p.settle(4); check(e.asked.length === n + 2 && e.$('#ex-m-days .chart-p') === plot, 'and only once');
}
{ // without a server, or with one that is down, behind or of another chain: the four numbers of a node
  const plain = (t, e, what) => check(e.$$('#ex-stats .ex-stat').length === 4 && t.includes('Average block') && !t.includes('Circulating') && e.$('#ex-m-days').hidden && e.$('#ex-m-sends').hidden && !e.$('.lead') && !e.$('.ex-two'), 'the overview of a node alone: ' + what);
  let e = explorer(chain(), at36), t = await e.go('explorer'); plain(t, e, 'off'); check(!t.includes('explorer server'), 'no word of a server');
  e = explorer(chain(), at36, () => { throw new Error(EVIL); }); t = await e.go('explorer'); plain(t, e, 'down'); check(t.includes(`The explorer server could not be read (${EVIL}). So only what the node itself can tell is here.`) && !e.box.querySelector('img'), 'down, in words');
  e = explorer(chain(36500), { tip: () => 36500 }, real()); t = await e.go('explorer'); plain(t, e, 'behind'); check(t.includes('The explorer server is 500 blocks behind the chain.'), 'behind, in words');
  e = explorer(chain(35000), { tip: () => 35000 }, real()); t = await e.go('explorer'); plain(t, e, 'ahead'); check(t.includes('The explorer server is 1,000 blocks ahead of the node.'), 'ahead, in words');
  e = explorer(chain(), at36, real(OTHER_CHAIN)); t = await e.go('explorer'); plain(t, e, 'another chain'); check(t.includes('The explorer server’s newest block is not the node’s.'), 'another chain, in words');
  // two miners found the newest height: the server has the other one's block, and the same chain below it
  for (const overview of [{ ...REAL.overview, id: id(9) }, { ...REAL.overview, id: id(9), height: '35998' }]) {
    e = explorer(chain(), at36, real({ overview })); t = await e.go('explorer');
    check(t.includes('Circulating') && !t.includes('newest block is not') && e.asked.some(([w, a]) => w === 'block' && a.height === overview.height - 10), 'another newest block for a moment is no other chain, at ' + overview.height);
  }
  e = explorer(chain(), at36, real({ days: { height: '36000', days: REAL.days.days.slice(0, 1) }, sends: { height: '36000', sends: [], next: null } })); t = await e.go('explorer'); check(/Hash rate–after the first whole day/.test(t) && t.includes('No send is in a block yet.'), 'the chain\'s first day');
}
const bend = (o) => (Array.isArray(o) ? o.map(bend) : o && typeof o === 'object' ? Object.fromEntries(Object.entries(o).map(([k, v]) => [k, k === 'kind' ? v : bend(v)])) : EVIL);
{ // without a server, what the node itself counts stands under the four: read again at a new block, and never beside a server's
  const S = { height: 36000, hashrate: 61200, mined_goose: '78814.1578346', max_goose: '10000000', next_reward_goose: '2.18063185', burned_goose: '25493.02117906', today: { complete: true, sends: 319, sent_goose: '3889.59437144', fees_goose: '3.19015922', burned_goose: '314.99676452' } };
  let say = () => S, tip = 36000; const stats = (e) => e.$$('#ex-stats .ex-stat').slice(4).map((s) => s.textContent.replace(/ (?=GOOSE|kH)/, '')), said = (e) => e.$('#ex-m-src').textContent, asks = (e) => e.calls.filter(([n]) => n === 'chain.stats').length;
  const open = (server) => explorer((n, a) => (n === 'chain.stats' ? say() : chain(tip)(n, a)), { tip: () => tip }, server);
  let e = open(); await e.go('explorer'); const utc = 'since 00:00 UTC';
  check(stats(e).join() === `Hash rate61.20kH/sby how hard the newest block was to find,Mined78,814.15GOOSEof 10,000,000 that can ever be,Next reward2.1806GOOSEfor the next block,Burned25,493.02GOOSEgone for good,Sends today319${utc},Sent today3,889.59GOOSE${utc},Fees today3.19GOOSE${utc},Burned today314.99GOOSE${utc}` && said(e) === '', 'the node\'s own totals: ' + stats(e));
  e.X.tick(); await e.p.settle(4); check(asks(e) === 1, 'not asked again while the chain stands'); tip++; e.X.tick(); await e.p.settle(4); check(asks(e) === 2, 'but at a new block');
  say = () => { throw new Error(EVIL); }; tip++; e.X.tick(); await e.p.settle(4); check(stats(e).length === 8 && said(e) === `The chain’s totals could not be read just now (${EVIL}).` && !e.$('img'), 'what was read stays, under a note: ' + said(e));
  say = () => ({ ...S, hashrate: null, burned_goose: null, today: null }); e = open(); await e.go('explorer'); check(stats(e).length === 3 && stats(e)[0].startsWith('Hash rate–') && said(e) === 'The node gave no totals for today, or they don’t add up.', 'no day: ' + stats(e) + said(e));
  say = () => ({ ...S, today: { ...S.today, complete: false } }); e = open(); await e.go('explorer'); check(stats(e).length === 8 && said(e) === 'Today’s totals are short: the node could not read every block of the day.', 'a day cut short');
  say = () => bend(S); e = open(); await e.go('explorer'); check(!e.$('img') && stats(e).slice(0, 4).every((s) => s.includes('?')), 'hostile numbers: ' + stats(e));
  tip = 36000; e = open(real()); await e.go('explorer'); check(asks(e) === 0, 'with a server the node is not asked'); e = open(); await e.go('blocks'); check(asks(e) === 0, 'nor on another page');
  say = () => S;
  for (const [server, reason] of [
    [() => { throw new Error('the explorer server did not answer'); }, 'did not answer'],
    [() => { throw new Error('the explorer server is still reading the chain'); }, 'still reading the chain'],
    [() => null, 'does not read'],
    [real({ overview: { ...REAL.overview, height: '35989' } }), '11 blocks behind'],
    [real(OTHER_CHAIN), 'newest block is not the node’s'],
  ]) {
    e = open(server); await e.go('explorer');
    check(asks(e) === 1 && stats(e).length === 8 && said(e).includes(reason) && e.$$('#ex-seg a').length === 2, 'first probe falls back to today’s totals: ' + reason);
  }
  const amounts = { mined: '9007199254740993', burned: '2', circulating: '9007199254740991' };
  for (const [totals, good] of [[amounts, true], [{ ...amounts, circulating: '9007199254740990' }, false], [{ mined: '2', burned: '3', circulating: '0' }, true]]) {
    e = open(real({ overview: { ...REAL.overview, ...totals } })); await e.go('explorer');
    check(good ? asks(e) === 0 && e.seen().includes('Circulating') : asks(e) === 1 && said(e).includes('totals don’t fit'), 'exact circulating total: ' + JSON.stringify(totals));
  }
}
{ // the list of blocks: the node's, with what the server knows of each
  const e = explorer(chain(), at36, real()), t = await e.go('explorer/blocks'.slice(9)), l = cells(e, '#ex-list');
  check(l.length === 20 && /^36,000 \| .* ago \| goose1rclulz…pq5sa5tr \| 23 \| 3 \| 2\.18063233 \| 0\.03000175$/.test(l[0]) && /\| – \| 0 \| – \| –$/.test(l[5]), 'reward, fees and miners paid, by the block\'s id: ' + [l[0], l[5]]);
  check(t.includes('Miners paid, reward and fees come from the explorer server, which has read every block up to 36,000.') && e.asked.at(-1).join() === 'blocks,[object Object]' && !('before' in e.asked.at(-1)[1]), 'and where that is from');
  check(e.$$('#ex-seg a').map((a) => a.textContent).join() === 'Overview,Blocks,Sends,Holders,Charts' && e.$('#ex-seg [aria-current]').textContent === 'Blocks', 'the server\'s own pages are linked');
  await e.go('blocks/35000'); check(e.asked.at(-1)[1].before === 35001, 'an older page asks for its own blocks');
  const off = explorer(chain(), at36); await off.go('blocks'); check(!!off.$('.ex-id') && off.$$('#ex-seg a').length === 2, 'without a server the list is as it was');
  for (const delta of [-11, 11]) {
    const far = explorer(chain(), at36, real({ blocks: { ...REAL.blocks, height: String(36000 + delta) } }));
    await far.go('blocks');
    check(!!far.$('.ex-id') && far.$('#ex-m-src').textContent.includes(delta < 0 ? '11 blocks behind' : '11 blocks ahead'), 'block list omits extras and gives the height reason: ' + delta);
  }
}
{ // a block: the whole reward, where it went and what each miner got
  const B = REAL['block-split'], P = REAL['block-payout'], blk = (o) => (n, a) => { if (n !== 'chain.block') throw new Error('not asked for'); if (a.height !== (o?.height ?? 36000)) return chain()(n, a);
    return { id: B.id, height: 36000, time: 1798080000, miner: OTHER, tx_count: 0, prev: id(199), confirmations: 1, size_bytes: 900, txs: [], split: B.miners.map((m, i) => ({ address: m.addr, weight: 23 - i })), ...o }; };
  const dev = { ...at36, devShare: () => true };
  let e = explorer(blk(), dev, real({ block: B })), t = await e.go('block/36000');
  for (const want of ['The whole reward2.18063233 GOOSE', 'To the miners0.43176507 GOOSE 23 miners paid', 'To the goose pool0.6476478 GOOSE for GPU science', 'To the science vault1.07941314 GOOSE', 'To the dev wallet0.02180632 GOOSE', 'Fees of its sends0.03000175 GOOSE', 'Fees burned0.00900051 GOOSE', 'Fees to the goose pool0.01200073 GOOSE', 'Fees to the dev wallet0.00900051 GOOSE']) check(t.includes(want), 'the block says: ' + want);
  check(!t.includes('Science paid out') && cells(e, '#ex-b-split')[0].includes(' | 0.02656669 | ') && e.asked.at(-1)[1].height === 36000, 'what each miner got: ' + cells(e, '#ex-b-split')[0]);
  e = explorer(blk({ id: P.id, height: 34560, split: [], miner: P.miners[0].addr }), dev, real({ block: P })); t = await e.go('block/34560');
  check(t.includes('Science paid out by the goose pool4,979.53585028 GOOSE starts locked') && t.includes('Science paid out by the vault3,241.15037404 GOOSE') && t.includes('1 miner paid') && cells(e, '#ex-b-split')[0].endsWith('| 0.43190188 | 100.00%'), 'a payout day');
  const none = (t, says, what) => check(t.includes(says) && !t.includes('The whole reward') && !t.includes('MinerAmount'), 'no reward: ' + what);
  none(await explorer(blk(), at36, real({ block: B })).go('block/36000'), 'The explorer server’s numbers for this block don’t add up.', 'a part left over where no dev wallet is');
  none(await explorer(blk(), dev, real({ block: { ...B, miners: B.miners.slice(1).concat({ addr: ME, amount: '99999999999' }) } })).go('block/36000'), 'don’t add up', 'miners paid more than there was');
  e = explorer(blk(), dev, real({ block: { ...B, reward: EVIL, miners: [{ addr: EVIL, amount: EVIL }] } })); none(await e.go('block/36000'), 'don’t add up', 'hostile numbers'); check(!e.box.querySelector('img'), 'a hostile block');
  none(await explorer(blk(), dev, real({ block: { ...B, id: id(7) } })).go('block/36000'), 'The explorer server has another block at this height, so this is not shown.', 'another branch');
  none(await explorer(blk(), dev, () => { throw new Error('gone'); }).go('block/36000'), 'The explorer server could not be read (gone), so this is not shown.', 'down');
  none(await explorer(blk(), dev, (w, a) => { if (w === 'block') throw new Error('the explorer server has no such block'); return real()(w, a); }).go('block/36000'), 'The explorer server has not reached this block yet, so this is not shown.', 'not read yet');
  t = await explorer(blk(), dev).go('block/36000'); check(!t.includes('reward went') && !t.includes('explorer server'), 'no server, no word of it');
  e = explorer(blk({ miner: null, height: 0, split: [] }), dev, real()); await e.go('block/0'); check(e.asked.every(([w]) => w !== 'block') && e.$('#ex-b-rw').hidden, 'the first block has no reward');
  for (const delta of [-11, -10, 10, 11]) {
    t = await explorer(blk({ id: P.id, height: 34560 }), dev, real({ overview: { ...REAL.overview, height: String(36000 + delta), id: blockId(36000 + delta) },
      block: a => a.height === 34560 ? P : real()('block', a) })).go('block/34560');
    check(Math.abs(delta) <= 10 ? t.includes('The whole reward') : !t.includes('The whole reward') && t.includes('11 blocks'), 'old block uses the overview tip: ' + delta);
  }
}
{ // the server's own pages
  let e = explorer(chain(), at36, real()), t = await e.go('sends');
  check(/^36,000 \| .* ago \| goose1mftry7…rs3mjl4x → goose1twp8v0…nssp48v8 \| 5\.60310723 \| 0\.01000079$/.test(cells(e, '#ex-m-list')[0]) && t.includes('From the explorer server, which has read every block up to 36,000.') && e.$('#ex-m-pg').innerHTML.includes('href="#explorer/sends/37730910209"') && e.$('#ex-seg [aria-current]').textContent === 'Sends', 'all sends: ' + cells(e, '#ex-m-list')[0]);
  check(e.p.document.activeElement === e.$('#ex-m-h'), 'its heading gets the keyboard');
  await e.go('sends/37730910209'); check(e.asked.at(-1)[1].before === '37730910209' && e.$('#ex-m-pg a').getAttribute('href') === '#explorer/sends', 'an older page');
  t = await e.go('waiting'); check(cells(e, '#ex-m-list')[0] === 'goose1x5qcdx…sqgrp2wy → goose1twp8v0…nssp48v8 | 1.23456789 | 0.01000063' && t.includes('Another node may know others.') && !e.$('#ex-m-list [data-ago]'), 'waiting sends: ' + cells(e, '#ex-m-list')[0]);
  t = await e.go('top'); const l = cells(e, '#ex-m-list');
  check(l[0] === '1 | goose1w46h2a…6s7t5jf2 | 3,528.50946789 | 0.00 | 6.6174%', 'the top: ' + l[0]);
  check(e.$('#ex-m-list thead').textContent.endsWith('Of circulating') && l[1].includes('The goose pool | 3,383.66573293') && l[4].includes('The science vault') && t.includes('An address is not a person') && !!e.$(`#ex-m-list a[href="#explorer/address/${REAL.top.top[0].addr}"]`), 'the chain\'s own accounts by name: ' + l[1]);
  const top = e.$('#ex-m-list table.ex-top'), cssTop = readFileSync(join(UI, 'app.css'), 'utf8');
  const topRow = top && top.querySelector('tbody tr');
  check(!!top && top.querySelectorAll('thead th').length === 5 && !!topRow && topRow.children.length === 5 && !!top.querySelector('thead th.r.fee') && !!top.querySelector('td.r.fee') && /@media \(max-width:760px\)\{[\s\S]*\.ex-t :is\(\.fee,\.wide\)\{display:none\}[\s\S]*\.ex-top th,\.ex-top td\{padding-inline-end:2px\}[\s\S]*\.ex-top th:last-child,\.ex-top td:last-child\{padding-inline-end:0\}[\s\S]*\.ex-top thead th\{letter-spacing:0\}[\s\S]*\.ex-top td\.r b\{font-size:13px\}/.test(cssTop), 'on a phone the locked-part column leaves the holders table, and the remaining columns tighten so every language and a 5-digit hold still fit');
  await e.go('sends'); check(!e.$('#ex-m-list table.ex-top'), 'sends keep their own table');
  await e.go('top');
  e = explorer(chain(), { ...at36, me: () => REAL.top.top[0].addr }, real({ top: { height: '36000', top: [{ ...REAL.top.top[0], balance: '100000000', locked: '50000000' }] } })); await e.go('top'); check(/you goose1.* \| 1\.50 \| 0\.50 \|/.test(cells(e, '#ex-m-list')[0]), 'locked coins count, and "you": ' + cells(e, '#ex-m-list'));
  for (const p of ['sends', 'waiting', 'top']) {
    e = explorer(chain(), at36); t = await e.go(p); check(t.includes('This page needs an explorer server.') && e.$$('#ex-seg a').length === 2, p + ': off');
    e = explorer(chain(), at36, () => { throw new Error(EVIL); }); t = await e.go(p); check(t.includes('The explorer server could not be read. ' + EVIL) && !e.box.querySelector('img') && !!e.$('[data-act="ex-again"]'), p + ': down');
    e = explorer(chain(), at36, () => new Promise(() => {})); t = await e.go(p); check(t.includes('Reading…'), p + ': loading');
    e = explorer(chain(), at36, real({ [p]: { height: '36000', [p === 'top' ? 'top' : 'sends']: [], next: null } })); t = await e.go(p); check(t.includes('Nothing here.'), p + ': empty');
    e = explorer(chain(), at36, real({ [p]: bend(REAL[p]) })); await e.go(p); check(!e.box.querySelector('img') && e.$$('#ex-m-list tbody tr').length > 0 && !e.$$('#ex-m-list a').length, p + ': hostile');
  }
  for (const [p, what] of [['sends', 'sends'], ['waiting', 'waiting'], ['top', 'top'], ['charts', 'days']]) {
    for (const delta of [-11, -10, 10, 11]) {
      e = explorer(chain(), at36, real({ [what]: { ...REAL[what], height: String(36000 + delta) } })); t = await e.go(p);
      check(Math.abs(delta) <= 10 ? !!e.$('#ex-m-list table, #ex-m-list .chart') : !e.$('#ex-m-list table, #ex-m-list .chart') && t.includes(delta < 0 ? '11 blocks behind' : '11 blocks ahead'), p + ' uses its own tip: ' + delta);
    }
  }
  let outage;
  e = explorer(chain(), at36, (what, args) => {
    if (outage === '404') return { off: true };
    if (outage) throw new Error(outage);
    return real()(what, args);
  });
  await e.go('sends');
  for (const fault of ['404', '503: still reading the chain', 'connection refused']) {
    outage = fault; e.refresh(); await e.p.settle(4);
    check(!e.$('#ex-m-list table, #ex-m-kinds a, #ex-m-pg a') && !e.$('#ex-m-src').textContent && e.$$('#ex-seg a').length === 2, 'outage clears the open page: ' + fault);
    outage = null; e.refresh(); await e.p.settle(4);
    check(!!e.$('#ex-m-list table') && !!e.$('#ex-m-kinds a') && !!e.$('#ex-m-pg a') && !!e.$('#ex-m-src').textContent && e.$$('#ex-seg a').length === 5, 'open page recovers: ' + fault);
  }
  // a new block: the newest page is read again, an older one is not
  let tip = 36000; e = explorer(chain(), { tip: () => tip }, real()); await e.go('sends'); let n = e.asked.length; tip++; e.X.tick(); await e.p.settle(4); check(e.asked.slice(n).map(([w]) => w).join() === 'overview,sends', 'the newest sends follow the chain');
  await e.go('sends/9'); n = e.asked.length; tip++; e.X.tick(); await e.p.settle(4); check(e.asked.length === n, 'an older page stays');
}
{ // time passes: the ages move on, and the rows (with the keyboard and a selection on them) stay
  const every = [], e = explorer(on(holds({ sends: [send(1, OTHER, ME)] })), { every: (fn) => every.push(fn) }); await e.go('address/' + ME); const row = e.$('#ex-a-sends tr.click'), was = row.textContent;
  runInContext('{ const now = Date.now() + 864e5; Date.now = () => now; }', e.p.window); e.X.tick(); check(e.$('#ex-a-sends tr.click') === row, 'an older line is not drawn again');
  every[0](); check(row.isConnected && row.textContent !== was && / d ago/.test(row.textContent), 'its age is new');
  const clock = (days) => runInContext(`GOOSE_BASE.clock(Date.now() / 1000 - ${days} * 86400)`, e.p.window), year = String(new Date().getFullYear() - 1).slice(2);
  check(/^[A-Z][a-z]{2} \d\d:\d\d$/.test(clock(3)) && clock(400).includes(year) && !/^[A-Z]/.test(clock(400)), 'a time over 7 days ago has its date: ' + clock(400));
}
{ // An overview says which chain the server extends, even when the newest blocks are unavailable.
  const paths = ['explorer', 'blocks', 'block/36000', 'sends', 'waiting', 'top', 'charts', 'address/' + A];
  const local = (n, a) => n === 'chain.block' ? { id: REAL.overview.id, height: a.height, miner: OTHER }
    : n === 'chain.address' ? its()(n, a) : chain()(n, a);
  for (const [tip, height, noList] of [[36000, 36000, false], [36000, 35990, false], [36000, 36005, false], [36000, 36000, true]]) {
    const node = (n, a) => n === 'chain.blocks' && noList ? new Promise(() => {}) : local(n, a);
    const remote = real({ overview: { ...REAL.overview, height: String(height), id: id(9) }, block: { ...REAL['block-split'], id: id(9) } });
    for (const path of paths) {
      const e = explorer(node, { tip: () => tip }, remote), t = await e.go(path);
      check(t.includes('newest block is not the node’s') && e.$$('#ex-seg a').length === 2 &&
        !e.$('#ex-m-list table, #ex-m-list .chart, #ex-m-kinds a, #ex-list th.wide') && !t.includes('The whole reward'),
      'wrong chain stays off ' + path.split('/')[0] + ' at ' + height + (noList ? ' without the list' : ''));
    }
  }
  for (const overview of [REAL.overview, { ...REAL.overview, id: id(9) }]) {
    const e = explorer(local, at36, real({ overview }));
    await e.go('sends'); await e.go('charts');
    check(e.calls.filter(([n]) => n === 'chain.block').length === (overview === REAL.overview ? 1 : 2) && e.asked.filter(([n]) => n === 'overview').length === 1,
      'the next server page uses the checked overview, accepted or refused');
  }
  const unknown = explorer((n, a) => n === 'chain.block' ? { height: a.height } : local(n, a), at36, real());
  await unknown.go('explorer');
  check(unknown.seen().includes('The block could not be read.') && unknown.$$('#ex-seg a').length === 2, 'a block without an id does not establish the chain');
  let tip = 36000, fork = true;
  const changing = explorer((n, a) => {
    if (n !== 'chain.block') return local(n, a);
    tip = 36001;
    return { ...local(n, a), id: fork ? id(9) : REAL.overview.id };
  }, { tip: () => tip }, real());
  await changing.go('charts'); check(!changing.$('.ex-charts'), 'a tip replaced between replies is refused');
  fork = false; changing.X.tick(); await changing.p.settle(4);
  check(!!changing.$('.ex-charts') && changing.asked.filter(([n]) => n === 'overview').length === 2, 'a blocked Charts retries the comparison at the same height and accepts a healthy server');
  const landed = explorer((n, a) => { if (n === 'chain.block') tip++; return local(n, a); }, { tip: () => tip }, real());
  tip = 36000; await landed.go('explorer');
  check(landed.seen().includes('Circulating') && landed.calls.some(([n, a]) => n === 'chain.block' && a.height === 36000), 'a new block landing does not change the height compared');
}
{ // Recover a server page after a route-specific refusal, and preserve navigation focus.
  const local = (n, a) => n === 'chain.block' ? { ...REAL['block-split'], height: a.height, miner: OTHER } : chain()(n, a);
  let missing = true;
  const block = explorer(local, { ...at36, devShare: () => true }, (w, a) => {
    if (missing && w === 'block') throw new Error('the explorer server has no such block');
    return real({ block: REAL['block-split'] })(w, a);
  });
  await block.go('block/36000');
  check(block.$$('#ex-seg a').length === 5 && !!block.$('#ex-b-rw [data-act="ex-again"]'), 'a missing reward keeps the links and offers a retry');
  missing = false; block.X.acts['ex-again'](); await block.p.settle(4);
  check(block.seen().includes('The whole reward') && block.asked.filter(([w]) => w === 'overview').length === 2, 'Try again probes a fresh overview before restoring the missing reward');
  const old = explorer(local, at36, (w, a) => {
    if (w === 'sends' && a.before) throw new Error('this page of the list is too old: open its first page');
    return real()(w, a);
  });
  await old.go('sends/5');
  check(old.$$('#ex-seg a').length === 5 && !!old.$('#ex-m-list a[href="#explorer/sends"]'), 'expired sends keep server links and link to the first page');
  await old.go('top');
  check(old.asked.filter(([w]) => w === 'overview').length === 1, 'an expired cursor keeps the accepted verdict when changing pages');
  const off = explorer(local, at36, (w, a) => w === 'sends' ? { off: true } : real()(w, a));
  await off.go('sends');
  check(off.$$('#ex-seg a').length === 2 && off.seen().includes('There is none to ask yet.'), 'a detail that reads off removes the links and says the server is off');
  let detailOff = false;
  const partial = explorer(its(), at36, (w, a) => detailOff && w === 'history' ? { off: true }
    : detailOff && w === 'days' ? new Promise(() => {}) : real()(w, a));
  await partial.go('address/' + A);
  detailOff = true; await partial.go('address/' + A + '/mined');
  check(partial.$$('#ex-seg a').length === 2 && partial.$('#ex-a-sh').textContent === 'Newest sends', 'an off answer takes effect while another detail is pending');
  let up = true;
  const focus = explorer(local, at36, (w, a) => up ? real()(w, a) : { off: true });
  await focus.go('blocks');
  focus.$('#ex-seg a[href="#explorer/blocks"]').focus(); up = false; focus.refresh(); await focus.p.settle(4);
  check(focus.p.document.activeElement === focus.$('#ex-seg a[href="#explorer/blocks"]'), 'changing server links preserves keyboard focus on Blocks');
}
{ // A failed detail prompts a fresh check even on pages that normally stay put.
  for (const [path, detail, restored] of [['charts', 'days', '.ex-charts'], ['sends/9', 'sends', '#ex-m-list table'],
    ['blocks/36000', 'blocks', '#ex-list th.wide'], ['address/' + A, 'history', '#ex-m-kinds a']]) {
    let tip = 36000, fail = true;
    const e = explorer((n, a) => n === 'chain.address' ? its()(n, a) : chain(tip)(n, a), { tip: () => tip }, (w, a) => {
      if (w === detail && fail) throw new Error('busy');
      return real({ overview: { ...REAL.overview, height: String(tip), id: blockId(tip) } })(w, a);
    });
    await e.go(path);
    const failed = e.$$('#ex-seg a').length === 2 && e.seen().includes('busy');
    fail = false; tip++; e.X.tick(); await e.p.settle(4);
    check(failed && !!e.$(restored) && e.asked.filter(([w]) => w === 'overview').length === 2, 'failed detail recovers on the next block: ' + detail);
  }
  let fail = true;
  const e = explorer(chain(), at36, (w, a) => { if (w === 'days' && fail) throw new Error('busy'); return real()(w, a); });
  await e.go('charts'); fail = false; await e.go('sends');
  check(!!e.$('#ex-m-list table') && e.asked.filter(([w]) => w === 'overview').length === 2, 'a different page probes again after a failed detail');
}
{ // Retry a down server once for each new block, even on a block or address page.
  for (const path of ['block/36000', 'address/' + A]) {
    let tip = 36000;
    const local = (n, a) => n === 'chain.address' ? its({ height: tip, balance_goose: `${tip - 35990}.25`, next_before: 40 })(n, a) : { ...REAL['block-split'], height: a.height, miner: OTHER };
    const e = explorer(local, { tip: () => tip }, () => { throw new Error('gone'); });
    await e.go(path);
    const button = !!e.$('[data-act="ex-again"]');
    for (let i = 0; i < 5; i++) {
      tip++;
      for (let j = 0; j < 8; j++) { e.X.tick(); await e.p.settle(4); }
    }
    check(button && e.asked.map(([w]) => w).join() === Array(6).fill('overview').join(), 'down server offers Try again and is probed once per block: ' + path.split('/')[0]);
    if (path.startsWith('address')) {
      check(e.calls.filter(([n, a]) => n === 'chain.address' && !a.before).length === 1 && e.$$('#ex-a-sends tr.click').length === 1, 'failed retries keep the node sends from the initial scan');
      check(e.calls.filter(([n, a]) => n === 'chain.address' && a.before === 1).length === 6 && e.seen().includes('15.25 GOOSE') && e.seen().includes('Block 36,005')
        && e.$('#ex-a-pg a')?.getAttribute('href') === '#explorer/address/' + A + '/40', 'failed retries update the balance once per block and keep the older sends link');
    }
  }
}
{ // Keep the node list during a retry, then rescan if the recovered history fails its checks.
  let tip = 36000, finish;
  const e = explorer((n, a) => its({ height: tip, sends: [send(tip - 35999, OTHER, A)] })(n, a), { tip: () => tip }, (w, a) => {
    if (tip === 36000) throw new Error('gone');
    if (w === 'history') return new Promise(resolve => { finish = () => resolve(REAL.history); });
    return real({ address: { ...REAL.address, balance: '1' } })(w, a);
  });
  await e.go('address/' + A); tip++; e.X.tick();
  await new Promise(resolve => setTimeout(resolve, 200)); await e.p.settle(4);
  const scans = () => e.calls.filter(([n, a]) => n === 'chain.address' && !a.before).length;
  const row = () => e.$('#ex-a-sends tr.click')?.dataset.to;
  const kept = !!finish && scans() === 1 && row()?.endsWith(id(1));
  finish?.(); await e.p.settle(4);
  check(kept && scans() === 2 && row()?.endsWith(id(2)) && e.seen().includes('totals don’t fit'), 'a slow retry keeps the list, then scans once when the recovered server totals disagree');
}
{ // Keep checked pages visible while a new check is pending, then show a real outage.
  for (const path of ['block/36000', 'sends/9', 'address/' + A]) {
    let tip = 36000, stop;
    const local = (n, a) => path.startsWith('block') ? { ...REAL['block-split'], height: a.height, miner: OTHER } : its()(n, a);
    const e = explorer(local, { tip: () => tip }, (w, a) => w === 'overview' && tip > 36000
      ? new Promise((_, reject) => { stop = () => reject(new Error('gone')); }) : real()(w, a));
    await e.go(path); tip += 11; e.X.tick(); await e.p.settle(4);
    const fixed = !path.startsWith('address'), deferred = !stop;
    if (deferred) { e.refresh(); await e.p.settle(4); }
    check(fixed === deferred && !!stop && !e.seen().includes('11 blocks behind') && e.$$('#ex-seg a').length === 5, 'checked page stays visible until its next probe: ' + path.split('/')[0]);
    stop(); await e.p.settle(4);
    check(e.seen().includes('gone') && e.$$('#ex-seg a').length === 2 && e.asked.filter(([w]) => w === 'overview').length === 2, 'the next probe detects an outage: ' + path.split('/')[0]);
  }
}
{ // Changing pages at a new tip must not borrow the previous tip's verdict.
  let tip = 36000, finish;
  const e = explorer((n, a) => n === 'chain.block' && tip === 36001 && !finish
    ? new Promise(resolve => { finish = () => resolve(chain()(n, a)); }) : chain()(n, a), { tip: () => tip }, real());
  await e.go('sends'); tip++; e.X.tick(); await e.p.settle(4);
  await e.go('charts'); finish(); await e.p.settle(4);
  check(!!e.$('.ex-charts') && e.asked.filter(([w]) => w === 'overview').length === 3, 'navigation probes the new tip while the first check is pending');
}
{ // Both stages of an abandoned probe must leave a newer page alone.
  for (const stage of ['overview', 'chain.block']) {
    let finish;
    const e = explorer((n, a) => n === stage && !finish ? new Promise(resolve => { finish = () => resolve({ ...chain()(n, a), id: id(9) }); }) : chain()(n, a),
      at36, (w, a) => w === stage && !finish ? new Promise(resolve => { finish = () => resolve({ ...REAL.overview, id: id(9) }); }) : real()(w, a));
    await e.go('sends'); await e.go('charts');
    const before = e.calls.length;
    finish(); await e.p.settle(4); e.X.tick();
    check(e.calls.length === before && !!e.$('.ex-charts') && e.$$('#ex-seg a').length === 5, 'a late ' + stage + ' probe leaves Charts alone');
  }
}
{ // A previously served address falls back as soon as the server is too far behind.
  let tip = 36000;
  const e = explorer((n, a) => n === 'chain.block' ? { id: REAL.overview.id, height: a.height } : its()(n, a), { tip: () => tip },
    real({ waiting: { height: '36000', sends: [] } }));
  await e.go('address/' + A);
  const scans = () => e.calls.filter(([n, a]) => n === 'chain.address' && !a.before).length;
  check(scans() === 0 && e.seen().includes('Earned from science'), 'a quick server avoids a node history scan');
  tip += 11; e.X.tick(); await e.p.settle(4);
  check(scans() === 1 && e.seen().includes('11 blocks behind') && !e.seen().includes('Reading its sends…'), 'the node supplies sends on the first tick too far behind');
}
{ // A server failure and a node totals caveat are independent.
  for (const [stats, note] of [[() => ({ today: { complete: false } }), 'Today’s totals are short'],
    [() => { throw new Error('busy'); }, 'The chain’s totals could not be read just now (busy).']]) {
    const e = explorer((n, a) => n === 'chain.stats' ? stats() : chain()(n, a), at36, () => { throw new Error('gone'); });
    await e.go('explorer');
    check(e.$('#ex-m-src').textContent.includes('gone') && e.$('#ex-m-src').textContent.includes(note), 'both overview notes: ' + note);
  }
}
{ // two addresses that begin and end the same
  const twin = (a) => { for (let n = 0; ; n++) { const b = W.decodeAddress(a).slice(); b[20] = n & 255; b[21] = n >> 8; const t = W.encodeAddress(b); if (t !== a && t.slice(-1) === a.slice(-1)) return t; } };
  const from = REAL.history.lines[6].from, near = from.slice(0, 40) + (from[40] === 'q' ? 'p' : 'q') + from.slice(41), h = (l) => real({ history: { ...REAL.history, lines: [...REAL.history.lines, ...l] } }), last = REAL.history.lines[6];
  let e = explorer(its(), at36, h([{ ...last, id: id(8), from: near }])), t = await e.go('address/' + A);
  check(t.includes('Some addresses here look alike.') && e.$$('#ex-a-sends .chip.c').length === 2, 'a look-alike is marked, and so is the one it looks like');
  e = explorer(its(), at36, h([{ ...last, id: id(8), from: A.slice(0, 30) + (A[30] === 'q' ? 'p' : 'q') + A.slice(31) }])); await e.go('address/' + A); check(e.$$('#ex-a-sends .chip.c').length === 1, 'one that looks like the address itself');
  for (const other of [from, from.slice(0, 15) + (from[15] === 'q' ? 'p' : 'q') + near.slice(16), near.slice(0, -1) + (from.endsWith('q') ? 'p' : 'q')]) { e = explorer(its(), at36, h([{ ...last, id: id(8), from: other }])); t = await e.go('address/' + A); check(!t.includes('look alike'), 'the same address, or one that differs at an end, is none'); }
}
{ // the lines as a file
  const files = [], made = [], open = (server) => { const e = explorer(its(), { ...at36, saves: true }, server); e.p.window.Blob = function (p) { files.push(p.join('')); }; e.p.window.URL = { createObjectURL: () => 'blob:x', revokeObjectURL() {} }; const make = e.p.document.createElement; e.p.document.createElement = (t) => { const el = make(t); el.click = () => made.push(el.download); return el; }; return e; };
  let e = open(real()); await e.go('address/' + A); check(!!e.$('[data-act="ex-csv"]'), 'a button for the file'); e.X.acts['ex-csv']();
  const l = files[0].split('\r\n'), s = REAL.history.lines[5];
  check(made[0] === `goosecoin-${A.slice(6, 14)}-all.csv` && l.length === 9 && l[0] === 'time_utc,kind,amount_goose,fee_goose,locked_goose,from,to,block,send_id' && l[1] === '"2026-12-24","unlocked",34.87383542,"","","","","",""' && l[6] === `"2026-12-24 02:35:30","out",-0.03833057,0.01000097,"","${s.from}","${s.to}",${s.height},"${s.id}"`, 'the file: ' + made[0]);
  const F = '=HYPERLINK("http://x","y")'; e = open(real({ history: { ...REAL.history, lines: [{ ...s, from: F, to: '@x', id: '+1', height: '-1+1', amount: F, fee: '\t=1', time: F, kind: '-1+1' }] } })); await e.go('address/' + A); e.X.acts['ex-csv']();
  check(files[1].split('\r\n')[1] === `"","'-1+1","","","","'=HYPERLINK(""http://x"",""y"")","'@x","'-1+1","'+1"`, 'nothing in it is a formula: ' + files[1].split('\r\n')[1]);
  // every line of the address, one of a kind: amounts less fees make its balance, whatever was granted or paid by others
  const T = REAL.address, all = Object.entries({ in: T.received, out: T.sent, mined: T.mined, unlocked: T.unlocked, pool: T.science_pool, vault: T.science_vault }).map(([kind, amount]) => ({ height: '9', time: '1797000030', kind, amount, fee: kind === 'out' ? T.fees : '1000000' }));
  e = open(real({ history: { ...REAL.history, lines: all } })); await e.go('address/' + A); e.X.acts['ex-csv'](); const rows = files[2].split('\r\n').slice(1, -1).map((r) => r.split(',')), sum = (i) => rows.reduce((n, r) => n + (r[i] === '""' ? 0n : BigInt(Math.round(r[i] * 1e8))), 0n);
  check(rows.length === 6 && String(sum(2) - sum(3)) === T.balance && sum(4) === BigInt(T.science_pool) + BigInt(T.science_vault), 'the file adds up to the balance: ' + (sum(2) - sum(3)));
  e = explorer(its(), at36, real()); await e.go('address/' + A); check(!e.$('[data-act="ex-csv"]'), 'no button where a page cannot save a file');
}
{ // the charts
  let e = explorer(chain(), at36, real()), t = await e.go('charts');
  check(e.$('.ex-charts').children.length === 8 && e.$$('.chart-bars').length === 8 && e.$$('.chart-line').length === 2 && e.asked.at(-1)[0] === 'days', 'eight charts: ' + e.$$('.chart').length);
  const table = (n) => e.$$('.chart')[n].querySelectorAll('tbody tr').map((r) => r.textContent);
  check(table(6)[0].startsWith('23 Dec 2026') && table(6).at(-1).startsWith('12 Dec 2026') && table(6)[0].endsWith('4 H/s') && table(7)[0].endsWith('30 s') && table(0)[0].startsWith('24 Dec 2026'), 'the two lines hold whole days only: ' + [table(6)[0], table(6).at(-1), table(7)[0], table(0)[0]]);
  check(t.includes('The last bar is today so far') && t.includes('The rules aim for 30 s.'), 'what is not a whole day is said');
  e = explorer(chain(), at36, real({ days: { height: '36000', days: [{ ...REAL.days.days[0], science: '0' }] } })); t = await e.go('charts');
  check((t.match(/This shows after the chain’s first whole day\./g) || []).length === 2 && t.includes('No science was paid yet.') && e.$$('.chart-line').length === 0, 'the chain\'s first day says so');
  t = await explorer(chain(), at36, real({ days: { height: '36000', days: [] } })).go('charts'); check(t.includes('No send is in a block yet.') && !/NaN|undefined|null/.test(t), 'no days at all');
  e = explorer(chain(), at36, real({ days: bend(REAL.days) })); t = await e.go('charts'); check(!e.box.querySelector('img') && !e.$('.chart svg') && t.includes('cannot be read'), 'hostile days draw nothing');
}
{ // The server and node advance together without blanking the open charts.
  let tip = 36000, finish;
  const e = explorer(chain(), { tip: () => tip }, (w, a) => w === 'days' && tip === 36010
    ? new Promise(resolve => { finish = () => resolve({ ...REAL.days, height: String(tip) }); })
    : real({ overview: { ...REAL.overview, height: String(tip), id: blockId(tip) } })(w, a));
  await e.go('charts');
  let stays = true;
  for (let i = 0; i < 15; i++) {
    tip++; e.X.tick(); stays &&= !!e.$('.ex-charts'); await e.p.settle(4); stays &&= !!e.$('.ex-charts');
    if (tip === 36011) { stays &&= !!finish; finish?.(); await e.p.settle(4); }
  }
  check(stays && e.asked.filter(([w]) => w === 'days').length === 2, 'Charts stay visible over 15 blocks and refresh their days');
  tip = 36021; e.X.tick(); await e.p.settle(4);
  check(!e.$('.ex-charts') && e.seen().includes('21 blocks behind'), 'Charts hide after a finished days read is too far behind');
}
{ // hostile answers stay text, wherever they are
  const e = explorer(its(), at36, real({ history: { ...bend(REAL.history), lines: [...bend(REAL.history.lines), null, 7, { ...bend(REAL.history.lines[1]), kind: EVIL }, { kind: 'toString', amount: '5' }] }, waiting: bend(REAL.waiting), 'days-address': bend(REAL['days-address']),
    address: { ...REAL.address, sends_in: EVIL, first: bend(REAL.address.first), last: EVIL, first_from: { kind: 'send', addr: EVIL, id: EVIL }, science_pool: EVIL } }));
  const t = await e.go('address/' + A);
  { const h = explorer(chain(), at36, real({ overview: { ...bend(REAL.overview), height: '36000', id: REAL.overview.id }, sends: bend(REAL.sends), days: bend(REAL.days) })), u = await h.go('explorer'); check(!h.box.querySelector('img') && u.includes('totals don’t fit') && h.$('#ex-m-sends').hidden, 'a hostile overview'); }
  check(!e.box.querySelector('img') && t.includes('Earned from science') && t.includes(EVIL.slice(0, 12)) && !e.$$('a').some((a) => /[<"]/.test(a.getAttribute('href'))) && !e.$$('[data-to]').some((r) => r.dataset.to.includes('<')), 'hostile lines of an address');
}

// ---- the whole wallet over the made-up one: routes, the search box and Back
{
  const p = page('#explorer');
  for (const m of readFileSync(join(UI, 'dev', 'index.html'), 'utf8').matchAll(/<script src="([^"]+)"/g)) p.run('dev', m[1]);
  const tick = () => new Promise((r) => setTimeout(r, 450)), $ = (s) => p.document.querySelector(s), text = () => $('.ex').textContent, M = p.window.gooseMock;
  await tick(); await tick();
  check(text().includes('Next reward') && text().includes('Burned today'), 'the node\'s own totals in the wallet');
  p.go('explorer/address/' + M.addresses[0]); await tick();
  check(text().includes('Mum') && text().includes('Can be spent') && $('#ex-a-sends tr.click'), 'the address page in the wallet, with the address book\'s name');
  p.go('explorer/address/' + M.state.address); await tick();
  check($('#ex-a-k').textContent === 'Address you', 'the open wallet\'s own address');
  // every address leads to its page: in the list, in a block and at both ends of a send
  const links = (box) => $(box).querySelectorAll('a').map((a) => a.getAttribute('href')).filter((h) => h.startsWith('#explorer/address/goose1')).length;
  const back = () => $('.ex-nav .btn').getAttribute('href').slice(1), find = async (t) => { p.type($('#ex-q'), t); p.submit($('[data-form="ex-find"]')); await tick(); };
  p.go('explorer/blocks'); await tick();
  check(links('#ex-list') === 20, 'the block list links its finders');
  p.go('explorer/block/48203'); await tick();
  check(links('#ex-b-rec') === 1 && links('#ex-b-sends') === 4, 'a block links its finder and both sides of its sends');
  const tx = $('#ex-b-sends tr.click').dataset.to;
  p.go(tx); await tick();
  check(links('#ex-x-rec') === 2, 'a send links both its sides');
  // Back: from the address to the send, on through a second send and address, and never round in a circle
  const from = $('#ex-x-rec a').getAttribute('href').slice(1);
  p.go(from); check(back() === tx, 'Back from an address leads to the send it was opened from');
  p.go(from + '/48000'); check(back() === tx, 'Older is no step of its own');
  await tick(); const tx2 = $('#ex-a-sends tr.click').dataset.to, other = 'explorer/address/' + M.addresses.find((a) => !from.endsWith(a));
  p.go(tx2); check(back() === from + '/48000', 'Back from a send leads to the address');
  p.go(other); p.go(from); check(back() === other, 'an address after an address');
  p.go(back()); check(back() === tx2, 'and back again');
  p.go(back()); p.go(back()); p.go(back()); check(back() === 'explorer/block/48203', 'all the way: ' + back()); p.go(back()); check(back() === 'explorer/blocks', 'to the list');
  // the search box
  await find(' ' + M.addresses[1].toUpperCase() + ' '); check(p.window.location.hash === '#explorer/address/' + M.addresses[1], 'an address is found');
  await find('48,200'); check(p.window.location.hash === '#explorer/block/48200', 'a height still is');
  await find(tx.split('/').pop()); check(p.window.location.hash === '#' + tx, 'and the id of a send');
  await find('goose1abc'); check($('#ex-q-msg').textContent === 'An address is goose1 and 58 more letters and digits.' && p.window.location.hash === '#' + tx, 'half an address is not');
  const typo = M.addresses[1].slice(0, -1) + (M.addresses[1].endsWith('q') ? 'p' : 'q');
  await find(typo); check(/could not be read.*typo/.test(text()), 'an address with a typo says so: ' + text().slice(0, 200));
}

// ---- and with its made-up explorer server
{
  const p = page('#explorer'); p.window.location.search = '?server=on';
  for (const m of readFileSync(join(UI, 'dev', 'index.html'), 'utf8').matchAll(/<script src="([^"]+)"/g)) p.run('dev', m[1]);
  const go = async (h) => { p.go(h); await new Promise((r) => setTimeout(r, 900)); return p.document.querySelector('.ex').textContent; }, M = p.window.gooseMock;
  await go('wallet').catch(() => {}); let t = await go('explorer'); check(t.includes('Circulating') && t.includes('Newest sends') && p.document.querySelectorAll('#ex-seg a').length === 5, 'the overview in the wallet');
  t = await go('explorer/address/' + M.state.address); check(t.includes('Earned from science') && p.document.querySelectorAll('#ex-a-sends tbody tr').length > 20 && !p.document.querySelector('[data-act="ex-csv"]'), 'the wallet\'s own address; no file on the desktop');
  t = await go('explorer/block/46080'); check(t.includes('To the dev wallet') && t.includes('Science paid out by the vault'), 'a payout day\'s block');
  for (const [h, says] of [['blocks', 'Reward'], ['sends', 'From and to'], ['waiting', 'Another node may know others.'], ['top', 'The goose pool'], ['charts', 'Block time, average of the day']]) { t = await go('explorer/' + h); check(t.includes(says) && !/could not be read|undefined|NaN/.test(t), h + ' in the wallet'); }
}

console.log(`explorer screens: ${ok} ok, ${bad} failed`);
process.exit(bad ? 1 : 0);
