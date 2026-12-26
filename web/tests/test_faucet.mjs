// The Faucet tab's screen (ui/faucet.js) in a tiny page, with a made-up wallet and faucet behind `call` and the clock in
// the test's hands. The picture itself (faucet-scene.js) is not drawn.   sh web/tests/run.sh
import { page } from './dom.mjs';

let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const ME = 'goose1me', TX = 'c'.repeat(64);
const STATUS = { mode: 'live', cooldown: { active: false }, daily_pool: { cap_goose: '50', remaining_goose: '49', remaining_pct: 98 }, stats: {}, recent_claims: [], odds: [], config: {}, rocket: null };
const EGG = { mode: 'live', egg_type: 'white', amount_goose: '0.1', txid: TX, cooldown: { active: true, retry_after_secs: 1200, reason: 'claim' } };

// `answers`: what the wallet says to each command, a value or a function; `calls`: the commands asked
async function game(answers = {}, settings = { faucet_seen: true }) {
  const calls = [], toasts = [], sheets = [], waits = [], regular = [];
  let clock = 0;
  const p = page('', { performance: { now: () => clock }, setTimeout: (fn, ms) => waits.push({ fn, ms }), clearTimeout: (n) => { if (n) waits[n - 1] = null; }, CSS: { escape: String } });
  p.run('base.js'); p.run('faucet-scene.js'); p.run('faucet.js');
  const F = p.window.GOOSE_FAUCET, box = p.document.querySelector('#root'), $ = (s) => p.document.querySelector(s);
  p.window.GOOSE_FAUCET_SCENE.mount = () => new Proxy({}, { get: (o, k) => () => (k === 'getPickupReactionState' ? { inDelay: false, rampT: 1 } : undefined) });
  const say = { 'faucet.status': STATUS, 'faucet.attempt.start': { started: true, round: 'r_1' }, 'faucet.attempt.pickup': { egg_type: 'white', escape_mult: 1.12 }, ...answers };
  const call = async (name, args = {}) => { calls.push([name, JSON.parse(JSON.stringify(args))]); const a = say[name]; return typeof a === 'function' ? a(args) : a && JSON.parse(JSON.stringify(a)); };
  const px = { S: { tab: 'faucet', info: { address: ME, faucet: { configured: true, dev: false, payments: true } }, settings }, call, esc: String, num: String, shortA: String, ago: String, head: () => '', every: (fn, ms) => regular.push({ fn, ms }),
    onLeave() {}, openSheet: (title, html) => sheets.push(title + ' ' + html), pullWallet() {}, copyText() {}, toast: (...t) => toasts.push(t.join(' ')), oops: (e) => toasts.push(e.message), openSend() {}, $, RM: false };
  const show = async () => { box.innerHTML = F.view(px); F.wire(px); await p.settle(5); };
  px.show = show;
  px.setSet = async (args) => { calls.push(['settings.set', args]); Object.assign(px.S.settings, args); return true; };
  await show();
  const key = async (k, n = 1) => { while (n--) { clock += 100; $('#gf-canvas').on.keydown.forEach((fn) => fn({ key: k, preventDefault() {} })); await p.settle(1); } };
  return { p, $, box, calls, toasts, sheets, say, show, px,
    asked: (name) => calls.filter((c) => c[0] === name).map((c) => c[1]),
    // the hand goes from the box to the egg and back
    grab: async () => { await key('Enter'); await key('ArrowUp', 30); await key('ArrowDown', 30); await p.settle(5); },
    // the waits of `ms` pass
    pass: async (ms) => { const due = waits.map((w, i) => [w, i]).filter(([w]) => w && w.ms === ms); due.forEach(([, i]) => { waits[i] = null; }); due.forEach(([w]) => w.fn()); await p.settle(5); },
    poll: async (ms) => { regular.filter((r) => r.ms === ms).forEach((r) => r.fn()); await p.settle(5); } };
}

{ // the first visit says whose server it is; nothing is asked of it before Play, and Play is asked for once
  const g = await game({}, {});
  await g.poll(15000);
  check(g.box.textContent.includes('This game runs on its own server, not in your wallet. Playing sends your wallet address and network address there.') && g.calls.length === 0, 'the first screen asks the faucet nothing');
  g.$('#gf-play').on.click.forEach((fn) => fn()); await g.p.settle(10);
  check(g.calls[0][0] === 'settings.set' && g.calls[0][1].faucet_seen === true && g.asked('faucet.status').length === 1 && !!g.$('#gf-canvas'), 'Play is kept in the settings and opens the game');
  await g.show(); check(!g.$('#gf-play') && !!g.$('#gf-canvas'), 'the next visit goes straight to the game');
}
{ // one status call at a time, also over a visit of another tab
  let give; const slow = () => new Promise((r) => { give = () => r(JSON.parse(JSON.stringify(STATUS))); });
  const g = await game({ 'faucet.status': slow }), asked = () => g.asked('faucet.status').length;
  await g.poll(15000); await g.poll(15000);
  check(asked() === 1, 'a slow answer: the next looks are skipped');
  give(); await g.p.settle(5); check(asked() === 1, 'an answer in time needs no second look');
  await g.poll(15000); check(asked() === 2, 'the next look goes out again');
  await g.show(); check(asked() === 2, 'the tab opened again waits for the running look');
  give(); await g.p.settle(5); check(asked() === 3, 'and then asks for itself');
}
{ // the faucet has no claim for the round: the same claim goes once more, then it stops
  const lost = () => { throw new Error('The faucet took too long to answer. Try again in a moment.'); };
  const g = await game({ 'faucet.attempt.claim': lost, 'faucet.attempt.check': { outcome: 'active', claim: null } }), sent = () => g.asked('faucet.attempt.claim');
  await g.grab(); await g.pass(2500);
  check(sent().length === 2 && JSON.stringify(sent()[0]) === JSON.stringify(sent()[1]) && sent()[0].trajectory.length > 10, 'the same claim, once more');
  await g.pass(2500);
  check(sent().length === 2 && g.toasts.some((t) => t.startsWith('Claim did not complete')), 'then it stops, and says so');
  const n = g.calls.length; await g.pass(2500); await g.pass(4500); check(g.calls.length === n, 'nothing more is asked about it');

  const h = await game({ 'faucet.attempt.claim': lost, 'faucet.attempt.check': { outcome: 'active', claim: null } });
  await h.grab(); h.say['faucet.attempt.claim'] = { outcome: 'claim', confirmed: false, ...EGG }; await h.pass(2500);
  check(h.sheets.length === 1 && h.asked('faucet.attempt.claim').length === 2, 'a second claim that arrives pays the egg');
}
{ // a payout is called confirmed once the wallet's own node or pool has it in a block, to this address, with this amount
  const told = (g) => g.toasts.some((t) => t.includes('Payout confirmed on-chain'));
  for (const confirmed of [true, false]) {
    const g = await game({ 'faucet.attempt.claim': { outcome: 'claim', confirmed, ...EGG }, 'faucet.attempt.check': { outcome: 'claim', confirmed: true, claim: { ...EGG, confirmed: true } }, 'chain.tx': { status: 'unknown' } });
    await g.grab();
    check(g.asked('faucet.attempt.claim').length === 1 && g.sheets.length === 1, 'the egg is brought back');
    check(g.sheets[0].includes('Your wallet is waiting to see it in a block') && !/confirmed|claimed/i.test(g.sheets[0]), 'the sheet says who sent it, and that the wallet waits');
    await g.pass(15000);
    check(g.asked('chain.tx').length === 1 && g.asked('chain.tx')[0].id === TX && !told(g), 'not in a block yet: nothing is called confirmed');
    for (const other of [{ to: 'goose1other' }, { amount_goose: '0.01' }, { status: 'waiting' }]) { g.say['chain.tx'] = { status: 'mined', to: ME, amount_goose: '0.1', ...other }; await g.pass(15000); check(!told(g), 'not this payout: ' + Object.keys(other)); }
    g.say['chain.tx'] = { status: 'mined', to: ME, amount_goose: '0.1' }; await g.pass(15000);
    check(told(g) && g.asked('faucet.attempt.check').length === (confirmed ? 0 : 1), 'in a block: confirmed, and the faucet was asked no more than it had to be');
    const n = g.calls.length; await g.pass(15000); check(g.asked('chain.tx').length === 5 && g.calls.length === n, 'and the look is over');
  }
}
{ // payouts: a payment id opens that payment, anything else is no link, the address is there in full, and focus stays on its payout
  const ADDR = 'goose1' + '023456789acdefgh'.repeat(4).slice(6), NEW = 'e'.repeat(64), NOT_IDS = [null, 'demo_abc123', TX.slice(1), TX + 'c'];
  const list = (...ids) => ({ ...STATUS, recent_claims: ids.map((txid) => ({ address_masked: ADDR, egg_type: 'white', amount_goose: '0.10', txid, ts: 1 })) });
  const g = await game({ 'faucet.status': list(TX, ...NOT_IDS) }), shown = () => g.box.querySelectorAll('.gf-pay-addr'), href = (e) => e.getAttribute('href');
  g.$('[data-gftab="payouts"]').on.click.forEach((fn) => fn());
  const [link, ...others] = shown();
  check(link.tagName === 'A' && href(link) === '#explorer/tx/' + TX, 'a payout links to its payment');
  check(link.getAttribute('aria-label') === 'Open the payment of 0.10 GOOSE to ' + ADDR, 'the link says which payment it opens');
  NOT_IDS.forEach((id, i) => check(others[i].tagName === 'SPAN' && !others[i].closest('.gf-pay-row').querySelector('a'), 'no link for the id ' + id));
  check(link.textContent === ADDR, 'the full address is in the link');
  check(others.length === 4 && others.every((e) => e.textContent === ADDR), 'and in the payouts without one');
  link.focus(); g.say['faucet.status'] = list(NEW, TX); await g.poll(15000);
  const now = shown(), at = g.p.document.activeElement;
  check(now.length === 2 && href(now[0]) === '#explorer/tx/' + NEW && !link.isConnected, 'a newer payout goes on top, and the list is drawn again');
  check(at !== link && at.isConnected && at === now[1] && href(at) === '#explorer/tx/' + TX, 'focus is on the same payout in the new list');
}

console.log(`faucet screen: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
