// The Faucet tab's screen (ui/faucet.js) in a tiny page, with a made-up wallet and faucet behind `call` and the clock in
// the test's hands. The picture itself (faucet-scene.js) is not drawn.   sh web/tests/run.sh
import { page } from './dom.mjs';

let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const ME = 'goose1me', TX = 'c'.repeat(64);
const STATUS = { mode: 'live', cooldown: { active: false }, daily_pool: { cap_goose: '50', remaining_goose: '49', remaining_pct: 98 }, stats: {}, recent_claims: [], odds: [], config: {}, rocket: null };
const TOO_SLOW = 'The faucet took too long to answer. Try again in a moment.';
const EGG = { mode: 'live', egg_type: 'white', amount_goose: '0.1', txid: TX, cooldown: { active: true, retry_after_secs: 1200, reason: 'claim' } };

// `answers`: what the wallet says to each command, a value or a function; `calls`: the commands asked
async function game(answers = {}, settings = { faucet_seen: true }) {
  const calls = [], toasts = [], sheets = [], waits = [], regular = [], apps = [];
  let clock = 0, leave = null;
  const p = page('', { removeEventListener() {}, performance: { now: () => clock }, setTimeout: (fn, ms) => waits.push({ fn, ms }), clearTimeout: (n) => { if (n) waits[n - 1] = null; }, CSS: { escape: String } });
  p.run('base.js'); p.run('faucet-scene.js'); p.run('faucet.js');
  const F = p.window.GOOSE_FAUCET, box = p.document.querySelector('#root'), $ = (s) => p.document.querySelector(s);
  p.window.GOOSE_FAUCET_SCENE.mount = (_cv, app) => { apps.push(app); return new Proxy({}, { get: (o, k) => () => (k === 'getPickupReactionState' ? { inDelay: false, rampT: 1 } : undefined) }); };
  const say = { 'faucet.status': STATUS, 'faucet.attempt.start': { started: true, round: 'r_1' }, 'faucet.attempt.pickup': { egg_type: 'white', escape_mult: 1.12 }, ...answers };
  const call = async (name, args = {}) => { calls.push([name, JSON.parse(JSON.stringify(args))]); const a = say[name]; return typeof a === 'function' ? a(args) : a && JSON.parse(JSON.stringify(a)); };
  const px = { S: { tab: 'faucet', info: { address: ME, faucet: { configured: true, dev: false, payments: true } }, settings }, call, esc: String, num: String, shortA: String, ago: String, head: () => '', every: (fn, ms) => regular.push({ fn, ms }),
    onLeave: (fn) => { leave = fn; }, openSheet: (title, html) => sheets.push(title + ' ' + html), pullWallet() {}, copyText() {}, toast: (...t) => toasts.push(t.join(' ')), oops: (e) => toasts.push(e.message), openSend() {}, $, RM: false };
  const show = async () => { box.innerHTML = F.view(px); F.wire(px); await p.settle(5); };
  px.show = show;
  px.setSet = async (args) => { calls.push(['settings.set', args]); Object.assign(px.S.settings, args); return true; };
  await show();
  p.document.removeEventListener = () => {};
  const key = async (k, n = 1) => { while (n--) { clock += 100; $('#gf-canvas').on.keydown.forEach((fn) => fn({ key: k, preventDefault() {} })); await p.settle(1); } };
  return { key, p, F, $, box, apps, calls, toasts, sheets, say, show, px, leave: () => leave(), waiting: () => waits.filter(Boolean),
    // every wait passes, and the clock with it
    passAll: async () => { const due = waits.filter(Boolean); waits.fill(null); clock += Math.max(0, ...due.map((w) => w.ms)); due.forEach((w) => w.fn()); await p.settle(5); },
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
{ // the tab is left and opened again while the egg's claim waits for its moment, and while it is on its way: one claim, and it pays
  let give;
  const g = await game({ 'faucet.status': { ...STATUS, config: { sensitivity: { min_roundtrip_ms: 8000 } } }, 'faucet.attempt.claim': () => new Promise((r) => { give = () => r({ outcome: 'claim', confirmed: false, ...EGG }); }), 'faucet.attempt.check': { outcome: 'active', claim: null } }), sent = () => g.asked('faucet.attempt.claim').length;
  await g.grab();
  check(sent() === 0 && g.waiting().length > 0, 'a round over sooner than the faucet allows waits before the claim');
  g.leave(); await g.show(); await g.pass(500);
  check(!g.toasts.some((t) => t.startsWith('Claim did not complete')) && g.asked('faucet.attempt.check').length === 0, 'the new visit waits for it');
  await g.passAll(); check(sent() === 1, 'the claim goes out');
  await g.pass(1000); await g.pass(1000); check(sent() === 1 && g.asked('faucet.attempt.check').length === 0, 'and only once while it is on its way');
  give(); await g.p.settle(5); g.say['faucet.attempt.check'] = { outcome: 'claim', confirmed: false, claim: { ...EGG, confirmed: false } };
  await g.pass(1000); check(g.sheets.length === 1, 'then the egg is paid');
}
const later = () => { const l = {}; l.answer = () => new Promise((give, fail) => { l.give = (r) => give(r); l.fail = (m) => fail(new Error(m)); }); return l; };
const GONE = () => { throw new Error('unknown or expired round; start again from the bottom pad'); };
const BITE = { active: true, retry_after_secs: 60, reason: 'bite' }, NO = 'Claim could not complete', SLOW = { ...STATUS, config: { sensitivity: { min_roundtrip_ms: 8000 } } };
const last = (g) => g.apps.at(-1), told = (g, what) => g.toasts.filter((t) => t.startsWith(what)).length;
// the rounds are r_1, r_2 ...; the wallet has dropped r_1 and knows the others
const rounds = () => { let n = 0; return { 'faucet.attempt.start': () => ({ started: true, round: 'r_' + (++n) }), 'faucet.attempt.check': (c) => (c.round === 'r_1' ? GONE() : { outcome: 'active', claim: null }) }; };
// the answer to a claim comes after the tab was left: while it is closed, or in the next visit
for (const back of [true, false]) for (const [name, reply, seen] of [
  ['refused', { outcome: 'rejected', reason: 'no', pending_verification: false }, (g) => told(g, NO + ' no') === 1 && last(g).phase === 'ready'],
  ['bitten', { outcome: 'bite', bitten: true, cooldown: BITE }, (g) => last(g).phase === 'locked' && last(g).cooldown.reason === 'bite'],
  ['paid', { outcome: 'claim', ...EGG, mode: 'demo', confirmed: true, cooldown: { active: false } }, (g) => g.sheets.length === 1 && last(g).phase === 'ready'],
  ['paid, not in a block yet', { outcome: 'claim', ...EGG, confirmed: false }, (g) => g.sheets.length === 1 && g.waiting().some((w) => w.ms === 15000)],
]) {
  const l = later(), g = await game({ ...rounds(), 'faucet.attempt.claim': l.answer }), when = name + (back ? ', in the next visit' : ', while away');
  await g.grab(); g.leave(); if (back) await g.show();
  l.give(reply); await g.p.settle(5); if (!back) await g.show();
  if (name === 'bitten') g.say['faucet.status'] = { ...STATUS, cooldown: BITE };
  const asked = g.asked('faucet.status').length; await g.pass(500); await g.pass(1000);
  if (name === 'bitten') check(g.asked('faucet.status').length > asked, 'a bite asks for a fresh status: ' + when);
  check(seen(g) && !last(g).pendingVerification && g.asked('faucet.attempt.check').length === 0, 'the answer is shown: ' + when);
  const said = g.sheets.length + g.toasts.length; g.leave(); await g.show(); await g.pass(500); await g.pass(1000);
  check(g.sheets.length + g.toasts.length === said && !last(g).pendingVerification, 'and it is shown once: ' + when);
  if (last(g).phase !== 'ready') continue;
  await g.key('Enter'); await g.key('ArrowUp', 15); await g.pass(6000);
  check(last(g).attemptToken === 'r_2' && last(g).phase === 'sneaking' && told(g, 'Claim did not') === 0, 'and the next round goes on: ' + when);
}
{ // a round the wallet has dropped: one more look, then the game opens again; a timer of that round leaves the next one alone
  const g = await game({ ...rounds(), 'faucet.attempt.claim': { outcome: 'pending', pending_verification: true } });
  await g.grab(); await g.pass(3500); await g.pass(1000);
  check(g.asked('faucet.attempt.check').length === 2 && told(g, 'Could not verify payout') === 1 && last(g).phase === 'ready', 'a dropped round is not asked about for a minute');
  const h = await game({ ...rounds(), 'faucet.attempt.claim': { outcome: 'pending', pending_verification: true } });
  await h.grab(); Object.assign(last(h), { pendingVerification: false, phase: 'ready' });
  await h.key('Enter'); await h.p.settle(5); await h.pass(3500);
  check(last(h).attemptToken === 'r_2' && h.asked('faucet.attempt.check').length === 0, 'the look at one round never asks about the next');
}
{ // the claim is called off after its wait, with the tab left meanwhile: the new visit says so and opens
  const g = await game({ ...rounds(), 'faucet.status': SLOW }); await g.grab(); const old = last(g);
  g.leave(); await g.show();
  old.koMovementBypassed = true; old.trajNormalized = old.trajNormalized.map((q, i) => ({ ...q, y: i % 2 ? 0.1 : 0.95 }));   // slept through by a goose that is awake now
  await g.passAll(); await g.pass(1000); await g.pass(500);
  check(g.asked('faucet.attempt.claim').length === 0 && last(g).phase === 'ready' && !last(g).pendingVerification && told(g, NO + ' Sneak cancelled.') === 1, 'a claim called off does not leave the next visit locked');
}
// the hand is back on the pad and the tab is left before the pickup is answered
for (const [name, end, seen] of [
  ['the egg is claimed once, and pays', (l) => l.give({ egg_type: 'white', escape_mult: 1.12 }), (g) => g.asked('faucet.attempt.claim').length === 1 && g.sheets.length === 1],
  ['a bite is shown', (l) => l.give({ bitten: true, cooldown: BITE }), (g) => g.asked('faucet.attempt.claim').length === 0 && last(g).cooldown.reason === 'bite'],
  ['a failure is told', (l) => l.fail('no line'), (g) => g.asked('faucet.attempt.claim').length === 0 && last(g).phase === 'ready' && told(g, NO + ' no line') === 1],
]) {
  const l = later(), g = await game({ ...rounds(), 'faucet.attempt.pickup': l.answer, 'faucet.attempt.claim': { outcome: 'claim', confirmed: false, ...EGG } });
  await g.grab(); g.leave(); await g.show();
  check(last(g).pendingVerification && g.asked('faucet.attempt.claim').length === 0, 'the new visit waits for the pickup');
  if (name.startsWith('a bite')) g.say['faucet.status'] = { ...STATUS, cooldown: BITE };
  end(l); await g.p.settle(5); for (let i = 0; i < 4; i++) await g.passAll();
  check(seen(g) && !last(g).pendingVerification, 'pickup answered after the tab was left: ' + name);
}
{ // an egg still in the hand is lost with the tab, and nothing after a locked wallet goes on
  const l = later(), g = await game({ ...rounds(), 'faucet.attempt.pickup': l.answer });
  await g.key('Enter'); await g.key('ArrowUp', 30); g.leave(); await g.show();
  check(last(g).phase === 'ready' && !last(g).pendingVerification, 'left on the way back: a fresh start');
  l.give({ egg_type: 'white' }); await g.p.settle(5); await g.passAll(); check(g.asked('faucet.attempt.claim').length === 0, 'and no claim');
  const m = later(), h = await game({ ...rounds(), 'faucet.attempt.pickup': m.answer });
  await h.grab(); h.F.onSessionReset(); h.leave(); await h.show(); m.give({ egg_type: 'white' }); await h.p.settle(5); await h.passAll();
  check(h.asked('faucet.attempt.claim').length === 0 && last(h).phase === 'ready', 'a locked wallet ends the round');
}
{ // a claim that never left the wallet is not sent again by the next visit
  const l = later(), g = await game({ ...rounds(), 'faucet.attempt.claim': l.answer, 'faucet.attempt.check': { outcome: 'active', claim: null } });
  await g.grab(); g.leave(); await g.show(); l.fail('could not save confirmation watch on disk; claim was not submitted'); await g.p.settle(5);
  await g.pass(500); await g.pass(1000);
  check(g.asked('faucet.attempt.claim').length === 1 && told(g, NO + ' could not save') === 1 && last(g).phase === 'ready', 'a claim that was not submitted: told, and not sent again');
}
{ // the last word on a payout comes from a check that was asked before the tab was left
  const l = later(), g = await game({ ...rounds(), 'faucet.attempt.claim': { outcome: 'pending', pending_verification: true }, 'faucet.attempt.check': l.answer });
  await g.grab(); await g.pass(3500); g.leave(); l.give({ outcome: 'payout_dropped', reason: 'dropped' }); await g.p.settle(5);
  g.say['faucet.attempt.check'] = GONE; await g.show(); await g.pass(500);
  check(told(g, 'Payout dropped before confirmation dropped') === 1 && last(g).phase === 'ready', 'a dropped payout is told by the next visit');
}
{ // the watch over a payout leaves a round alone while the claim itself still waits for its answer
  let n = 0; const g = await game({ ...rounds(), 'faucet.status': { ...STATUS, pending_confirm_rounds: ['r_1'] }, 'faucet.attempt.claim': { outcome: 'pending', pending_verification: true },
    'faucet.attempt.check': () => (n++ ? GONE() : { outcome: 'claim', confirmed: true, claim: EGG }) });
  await g.grab(); await g.pass(15000); await g.pass(3500); await g.pass(1000);
  check(g.sheets.length === 1 && told(g, 'Could not verify') === 0, 'a paid egg is shown, not "could not verify"');
}
{ // a late order: no longer "ready to pay"
  const late = { invoice: 'i_1', quantity: 1, amount_goose: '0.0100005', expires_in_secs: 0, in_grace: true, min_confs: 1, paid_txid: null };
  const g = await game({ 'faucet.status': { ...STATUS, payments_ready: true, rocket_payments_ready: true, rocket: { available: true, max_launches: 2, launches_remaining: 2, buyable_remaining: 2, cost_goose: '0.01', pending_invoice: late } } });
  g.$('#gf-rk-buy').on.click.forEach((fn) => fn()); await g.p.settle(3);
  check(g.box.textContent.includes('Order expired') && !g.box.textContent.includes('Ready to Pay') && g.box.textContent.includes('do not pay'), 'a late order does not say ready to pay');
}
{ // our clock is past the end of an order, the faucet's is not: it is asked every 4 seconds, not every second
  const inv = { invoice: 'i_1', quantity: 1, amount_goose: '0.0100005', expires_in_secs: 0, in_grace: false, min_confs: 1, paid_txid: null };
  const g = await game({ 'faucet.status': { ...STATUS, payments_ready: true, rocket_payments_ready: true, rocket: { available: true, max_launches: 2, launches_remaining: 2, buyable_remaining: 2, cost_goose: '0.01', pending_invoice: inv } },
    'faucet.rocket.check': { paid: false, expired: false, in_grace: false, expires_in_secs: 0 } });
  g.$('#gf-rk-buy').on.click.forEach((fn) => fn()); await g.p.settle(3);
  for (let i = 0; i < 5; i++) await g.poll(1000);
  check(g.asked('faucet.rocket.check').length === 1, 'an order past its end is not asked about every second');
  await g.key('x', 41); await g.poll(1000);
  check(g.asked('faucet.rocket.check').length === 2, 'but it is asked about again');
}
{ // a bar above the page moves the field: the hand follows at once
  const g = await game(), cv = g.$('#gf-canvas'), SC = g.p.window.GOOSE_FAUCET_SCENE; let top = 0;
  cv.getBoundingClientRect = () => ({ left: 0, top, width: SC.LOGICAL_W, height: SC.LOGICAL_H });
  const move = () => cv.on.pointermove.forEach((fn) => fn({ clientX: 300, clientY: 500, pointerType: 'mouse', pointerId: 1 }));
  await g.key('Enter'); move(); check(Math.round(last(g).hand.y) === 500, 'the hand is under the pointer');
  top = 44; g.F.onLayout?.(); move(); check(Math.round(last(g).hand.y) === 456, 'also right after the page moved');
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
{ // delayed /start + delayed /pickup: egg contact awaits start without an extra move, pickup rebases grace,
  // metallic eggs shorten shooCooldown, and returning to Start Here freezes in grabbed until pickup resolves
  let giveStart, givePickup, sceneApp = null;
  let clock = 0;
  const calls = [], toasts = [], sheets = [], waits = [], regular = [];
  const p = page('', {
    performance: { now: () => clock },
    setTimeout: (fn, ms) => waits.push({ fn, ms }),
    clearTimeout: (n) => { if (n) waits[n - 1] = null; },
  });
  p.run('base.js'); p.run('faucet-scene.js'); p.run('faucet.js');
  const F = p.window.GOOSE_FAUCET, box = p.document.querySelector('#root'), $ = (s) => p.document.querySelector(s);
  p.window.GOOSE_FAUCET_SCENE.mount = (_cv, app) => {
    sceneApp = app;
    const PICKUP_REACT_DELAY_MS = p.window.GOOSE_FAUCET_SCENE.PICKUP_REACT_DELAY_MS;
    const PICKUP_RAMP_MS = p.window.GOOSE_FAUCET_SCENE.PICKUP_RAMP_MS;
    return new Proxy({}, {
      get: (_o, k) => (..._a) => {
        if (k === 'getPickupReactionState') {
          if (app.phase !== 'carrying' || !app.pickupAtMs) return { inDelay: false, rampT: 0 };
          const el = clock - app.pickupAtMs;
          return el < PICKUP_REACT_DELAY_MS ? { inDelay: true, rampT: 0 } : { inDelay: false, rampT: Math.min(1, (el - PICKUP_REACT_DELAY_MS) / PICKUP_RAMP_MS) };
        }
        return undefined;
      },
    });
  };
  const say = {
    'faucet.status': STATUS,
    'faucet.attempt.start': () => new Promise((r) => { giveStart = () => r({ started: true, round: 'r_slow', ko_lucky: true, paid_ko_active: false }); }),
    'faucet.attempt.pickup': () => new Promise((r) => { givePickup = () => r({ egg_type: 'golden', escape_mult: 2.05 }); }),
    'faucet.attempt.claim': { outcome: 'claim', confirmed: false, ...EGG, egg_type: 'golden', amount_goose: '1.00' },
  };
  const call = async (name, args = {}) => { calls.push([name, JSON.parse(JSON.stringify(args))]); const a = say[name]; return typeof a === 'function' ? a(args) : a && JSON.parse(JSON.stringify(a)); };
  const px = { S: { tab: 'faucet', info: { address: ME, faucet: { configured: true, dev: false, payments: true } }, settings: { faucet_seen: true } }, call, esc: String, num: String, shortA: String, ago: String, head: () => '', every: (fn, ms) => regular.push({ fn, ms }),
    onLeave() {}, openSheet: (t, h) => sheets.push(t + ' ' + h), pullWallet() {}, copyText() {}, toast: (...t) => toasts.push(t.join(' ')), oops: (e) => toasts.push(e.message), openSend() {}, $, RM: false };
  box.innerHTML = F.view(px); F.wire(px); await p.settle(5);
  const key = async (k, n = 1, stepMs = 100) => { while (n--) { clock += stepMs; $('#gf-canvas').on.keydown.forEach((fn) => fn({ key: k, preventDefault() {} })); await p.settle(1); } };
  const passAll = async () => {
    const due = waits.map((w, i) => [w, i]).filter(([w]) => w);
    for (const [w, i] of due) {
      waits[i] = null;
      clock += w.ms;
      w.fn();
    }
    await p.settle(5);
  };

  sceneApp.rocket.state = 'idle'; sceneApp.rocket.padOwner = 'free'; sceneApp.rocket.waitLeft = 5.0;
  await key('Enter');
  // Climb to egg BEFORE /start returns (30 steps * 80ms = 2400ms, within skew budget) -> enters carrying + pickupPending.
  await key('ArrowUp', 30, 80);
  check(sceneApp.phase === 'carrying' && sceneApp.pickupPending === true, 'egg contact enters carrying + pickupPending even before /start resolves');
  check(calls.filter((c) => c[0] === 'faucet.attempt.pickup').length === 0, 'pickup waits for startPromise');
  const grabAt = sceneApp.pickupAtMs;

  // /start resolves after 300ms -> accelerates lucky rocket and defers /pickup by ~620ms so server round age clears 560ms.
  clock += 300;
  giveStart(); await p.settle(5);
  check(sceneApp.rocket.waitLeft <= 0.95, 'ko_lucky accelerates free rocket launch');
  check(calls.filter((c) => c[0] === 'faucet.attempt.pickup').length === 0, 'pickup defers until server minimum climb age clears');
  await passAll();
  check(calls.filter((c) => c[0] === 'faucet.attempt.pickup').length === 1, 'pickup fires automatically once minimum server climb age clears');

  // /pickup resolves after another 500ms -> pickupAtMs rebases to now-120 so 300ms of 420ms grace remain, and Golden shortens shooCooldown.
  clock += 500;
  givePickup(); await p.settle(5);
  check(sceneApp.pickupPending === false && sceneApp.pickupDone === true, 'pickup completes cleanly');
  check(sceneApp.pickupAtMs === clock - 120 && sceneApp.pickupAtMs > grabAt, 'delayed pickup rebases pickupAtMs to preserve reaction grace');
  check(sceneApp.goose.shooCooldown <= 1.4, 'golden egg shortens scientist shooCooldown');

  // Now verify immediate grabbed freeze on pad return while pickup is still pending, surviving pointerleave!
  sceneApp.phase = 'ready'; sceneApp.attemptToken = null; sceneApp.cooldown.active = false;
  await key('Enter');
  giveStart(); await p.settle(5);
  await key('ArrowUp', 30, 80);
  check(sceneApp.phase === 'carrying' && sceneApp.pickupPending === true, 'second round enters carrying while pickup pending');
  await key('ArrowDown', 30, 80);
  check(sceneApp.phase === 'grabbed' && !!sceneApp.claimQueued, 'returning to Start Here freezes in grabbed while pickup is in flight');
  // Pointer leaving canvas during grabbed MUST NOT cancel the queued claim.
  $('#gf-canvas').on.pointerleave.forEach((fn) => fn({ pointerType: 'mouse' }));
  await p.settle(2);
  check(sceneApp.phase === 'grabbed' && !!sceneApp.claimQueued, 'pointerleave does not cancel frozen grabbed return');
  givePickup(); await p.settle(10);
  check(calls.filter((c) => c[0] === 'faucet.attempt.claim').length === 1 && sheets.length === 1, 'queued claim fires as soon as pending pickup resolves');
}

{ // adversarial state-machine tests: bite before /start resolves, late /pickup error during active bite,
  // serialized /start after quick Escape restart, stalled /start skew disarm, and Escape in frozen grabbed
  let startResolvers = [];
  let pickupRejector = null;
  let clock = 1000;
  const calls = [], toasts = [], waits = [];
  const p = page('', {
    performance: { now: () => clock },
    removeEventListener: () => {},
    setTimeout: (fn, ms) => { waits.push({ fn, ms }); return waits.length; },
    clearTimeout: (n) => { if (n) waits[n - 1] = null; },
  });
  p.run('base.js'); p.run('faucet-scene.js'); p.run('faucet.js');
  const F = p.window.GOOSE_FAUCET, SC = p.window.GOOSE_FAUCET_SCENE, box = p.document.querySelector('#root'), $ = (s) => p.document.querySelector(s);
  let sceneApp = null, sceneHooks = null;
  SC.mount = (_cv, app, _sens, hooks) => {
    sceneApp = app; sceneHooks = hooks;
    return new Proxy({}, { get: (_o, k) => () => (k === 'getPickupReactionState' ? { inDelay: false, rampT: 1 } : undefined) });
  };
  const say = {
    'faucet.status': STATUS,
    'faucet.attempt.start': () => new Promise((r) => startResolvers.push(r)),
    'faucet.attempt.pickup': () => new Promise((_r, rej) => { pickupRejector = rej; }),
    'faucet.attempt.bite': { bitten: true, cooldown: { active: true, retry_after_secs: 60, reason: 'bite' } },
  };
  const call = async (name, args = {}) => { calls.push([name, JSON.parse(JSON.stringify(args))]); const a = say[name]; return typeof a === 'function' ? a(args) : a && JSON.parse(JSON.stringify(a)); };
  const px = { S: { tab: 'faucet', info: { address: ME, faucet: { configured: true, dev: false, payments: true } }, settings: { faucet_seen: true } }, call, esc: String, num: String, shortA: String, ago: String, head: () => '', every: () => {},
    onLeave() {}, openSheet() {}, pullWallet() {}, copyText() {}, toast: (...t) => toasts.push(t.join(' ')), oops: (e) => toasts.push('OOPS:' + e.message), openSend() {}, $, RM: false };
  box.innerHTML = F.view(px); F.wire(px); await p.settle(5);
  const key = async (k, n = 1, stepMs = 100) => { while (n--) { clock += stepMs; $('#gf-canvas').on.keydown.forEach((fn) => fn({ key: k, preventDefault() {} })); await p.settle(1); } };

  // 1) Local bite while /start is still pending: reports bite once /start returns and never overwrites bitten phase.
  await key('Enter');
  sceneHooks.triggerBiteVisuals(352, 220, true);
  await p.settle(3);
  check(sceneApp.phase === 'bitten' && sceneApp.bitePending === true, 'bite before /start keeps bitePending true');
  startResolvers.shift()({ started: true, round: 'r_bite_late', ko_lucky: true, paid_ko_active: false });
  await p.settle(10);
  check(sceneApp.phase === 'bitten' && sceneApp.attemptKoLucky === false, 'late /start during bite does not mutate gameplay state');
  check(calls.filter((c) => c[0] === 'faucet.attempt.bite' && c[1].round === 'r_bite_late').length === 1, 'bite before /start is reported once round resolves');

  // 2) Late /pickup rejection after an established local bite must NOT cancel the bite or show oops toast.
  sceneApp.phase = 'ready'; sceneApp.cooldown.active = false; sceneApp.attemptToken = null;
  await key('Enter');
  startResolvers.shift()({ started: true, round: 'r_pick_err', ko_lucky: false, paid_ko_active: false });
  await p.settle(5);
  await key('ArrowUp', 30, 80);
  check(sceneApp.phase === 'carrying' && typeof pickupRejector === 'function', 'pickup in flight');
  const oopsBefore = toasts.filter((t) => t.startsWith('OOPS:')).length;
  sceneHooks.triggerBiteVisuals(352, 200, true);
  await p.settle(3);
  pickupRejector(new Error('network blip'));
  await p.settle(10);
  check(sceneApp.phase === 'bitten', 'late /pickup error does not cancel an active bite');
  check(toasts.filter((t) => t.startsWith('OOPS:')).length === oopsBefore, 'late /pickup error after bite does not pop error toast');

  // 3) Quick Escape cancel + immediate restart serializes /start and clears free-KO / lucky state.
  sceneApp.phase = 'ready'; sceneApp.cooldown.active = false; sceneApp.attemptToken = null;
  sceneApp.attemptKoLucky = true; sceneApp.goose.koLeft = 5; sceneApp.goose.koSource = 'free';
  const startsBefore = calls.filter((c) => c[0] === 'faucet.attempt.start').length;
  await key('Enter');
  check(sceneApp.attemptKoLucky === false && sceneApp.goose.koLeft === 0, 'beginSneak clears stale lucky flag and free KO');
  await key('Escape');
  await key('Enter');
  await p.settle(5);
  check(calls.filter((c) => c[0] === 'faucet.attempt.start').length === startsBefore + 1, 'overlapping /start is serialized behind in-flight start');
  startResolvers.shift()({ started: true, round: 'r_stale_1', ko_lucky: false, paid_ko_active: false });
  await p.settle(5);
  check(calls.filter((c) => c[0] === 'faucet.attempt.start').length === startsBefore + 2, 'second /start dispatches cleanly once first finishes');

  // 4) Escape cancels frozen grabbed state while pickup is pending.
  startResolvers.shift()({ started: true, round: 'r_esc_grab', ko_lucky: false, paid_ko_active: false });
  await p.settle(5);
  await key('ArrowUp', 30, 80);
  await key('ArrowDown', 30, 80);
  check(sceneApp.phase === 'grabbed' && !!sceneApp.claimQueued, 'entered frozen grabbed while pickup pending');
  await key('Escape');
  check(sceneApp.phase === 'ready' && !sceneApp.claimQueued, 'Escape cancels frozen grabbed wait');

  // 5) Stalled /start exceeding server 3000ms climb skew budget disarms cleanly instead of sending doomed /pickup.
  const pickupsBefore = calls.filter((c) => c[0] === 'faucet.attempt.pickup').length;
  await key('Enter');
  await key('ArrowUp', 30, 140); // 4200ms climb while /start still pending!
  startResolvers.shift()({ started: true, round: 'r_skew', ko_lucky: false, paid_ko_active: false });
  await p.settle(10);
  check(sceneApp.phase === 'ready' && calls.filter((c) => c[0] === 'faucet.attempt.pickup').length === pickupsBefore, 'extreme /start skew disarms cleanly without doomed /pickup');
  check(toasts.at(-1).startsWith('Sneak cancelled ' + TOO_SLOW), 'and says the faucet was too slow');
}
{ // an order the faucet refuses: the button to buy works again
  const rocket = { available: true, cost_goose: '0.01', max_launches: 2, launches_used: 0, launches_remaining: 2, credits_ready: 0, credits_usable: 0, credits_banked: 0, credits_next_round: 0, credits_reorg_pending: 0, buyable_remaining: 2, min_confs: 1, pad_broken: false, locked_reason: '', pending_invoice: null };
  const g = await game({ 'faucet.status': { ...STATUS, payments_ready: true, rocket_payments_ready: true, rocket }, 'faucet.rocket.invoice': () => { throw new Error(TOO_SLOW); } });
  const click = async (s) => { g.$(s).on.click.forEach((fn) => fn()); await g.p.settle(5); };
  await click('#gf-rk-buy'); await click('[data-gfqty="1"]'); await click('#gf-mk-inv');
  check(g.toasts.includes(TOO_SLOW) && g.$('#gf-mk-inv').disabled === false, 'a failed order leaves the buy button on');
  await click('#gf-mk-inv'); check(g.asked('faucet.rocket.invoice').length === 2, 'and the next press asks again');
}

{ // real faucet-scene.js physics & AI tests: nest halo, KO-wake grace outside halo, edge shoo direction, coalesced batching
  let clock = 1000, nextRaf = null;
  const noop = () => {};
  const ctx = {
    canvas: {}, save: noop, restore: noop, scale: noop, translate: noop, rotate: noop,
    beginPath: noop, closePath: noop, moveTo: noop, lineTo: noop, arc: noop, arcTo: noop,
    ellipse: noop, bezierCurveTo: noop, quadraticCurveTo: noop, roundRect: noop, clip: noop,
    fill: noop, stroke: noop, fillRect: noop, strokeRect: noop, clearRect: noop, fillText: noop,
    strokeText: noop, setLineDash: noop, measureText: () => ({ width: 48 }),
    createLinearGradient: () => ({ addColorStop: noop }), createRadialGradient: () => ({ addColorStop: noop }),
  };
  const p = page('', {
    devicePixelRatio: 1,
    performance: { now: () => clock },
    requestAnimationFrame: (cb) => { nextRaf = cb; return 1; },
    cancelAnimationFrame: () => { nextRaf = null; },
    setTimeout: () => 1, clearTimeout: noop,
  });
  p.document.removeEventListener = noop; p.document.hidden = false;
  p.run('base.js'); p.run('faucet-scene.js'); p.run('faucet.js');
  const F = p.window.GOOSE_FAUCET, SC = p.window.GOOSE_FAUCET_SCENE, box = p.document.querySelector('#root'), $ = (s) => p.document.querySelector(s);
  let sceneApp = null, sceneApi = null;
  const origMount = SC.mount;
  SC.mount = (cv, app, sens, hooks) => { sceneApp = app; sceneApi = origMount(cv, app, sens, hooks); return sceneApi; };
  const call = async (n) => n === 'faucet.status' ? STATUS : n === 'faucet.attempt.start' ? { started: true, round: 'r_sc' } : { egg_type: 'golden', escape_mult: 2.05 };
  const px = { S: { tab: 'faucet', info: { address: ME, faucet: { configured: true, dev: false, payments: true } }, settings: { faucet_seen: true } }, call, esc: String, num: String, shortA: String, ago: String, head: () => '', every: noop,
    onLeave: noop, openSheet: noop, pullWallet: noop, copyText: noop, toast: noop, oops: noop, openSend: noop, $, RM: false };
  box.innerHTML = F.view(px);
  const cv = $('#gf-canvas');
  cv.getContext = () => ctx;
  cv.getBoundingClientRect = () => ({ left: 0, top: 0, width: 640, height: 540, right: 640, bottom: 540 });
  F.wire(px); await p.settle(8);
  const step = () => { if (nextRaf) { const cb = nextRaf; nextRaf = null; cb(clock); } };

  // 1) Real getPickupReactionState: nest halo (65px mouse / 85px touch) & KO-wake grace outside halo.
  sceneApp.phase = 'carrying'; sceneApp.pickupPending = false; sceneApp.pickupAtMs = clock; sceneApp.wakeGraceAtMs = 0;
  sceneApp.pointerType = 'mouse'; sceneApp.hand.x = SC.EGG_X; sceneApp.hand.y = SC.EGG_Y + 30;
  check(sceneApi.getPickupReactionState(clock + 150).inDelay === true, 'real scene keeps settling delay inside 65px mouse halo');
  sceneApp.hand.y = SC.EGG_Y + 75;
  check(sceneApi.getPickupReactionState(clock + 150).inDelay === false, 'real scene ends settling delay outside 65px mouse halo');
  sceneApp.pointerType = 'touch';
  check(sceneApi.getPickupReactionState(clock + 150).inDelay === true, 'real scene grants 85px settling halo for touch');
  // KO wake grace works even halfway down the yard (far outside halo).
  sceneApp.pointerType = 'mouse'; sceneApp.hand.y = SC.EGG_Y + 200; sceneApp.wakeGraceAtMs = clock;
  check(sceneApi.getPickupReactionState(clock + 150).inDelay === true, 'real scene preserves KO-wake grace outside nest halo');
  sceneApp.wakeGraceAtMs = 0;

  // 2) pickupReacted must NOT fire while pickupPending is true.
  sceneApp.pickupPending = true; sceneApp.pickupReacted = false; sceneApp.hand.y = SC.EGG_Y + 10;
  clock += 500; step();
  check(sceneApp.pickupReacted === false, 'pickupReacted does not fire prematurely while pickupPending');

  // 3) Scientist snap-chase ALWAYS hops away from player hand (even when goose is near right edge / center-line).
  sceneApp.pickupPending = false; sceneApp.pickupReacted = true; sceneApp.heldEggType = 'golden'; sceneApp.heldEscapeMult = 2.05;
  sceneApp.hand.x = 352; sceneApp.hand.y = 260; sceneApp.alertness = 0.25;
  sceneApp.goose.x = 460; sceneApp.goose.y = 260; sceneApp.goose.shooIdx = 0; sceneApp.goose.shooLeft = 1.5; sceneApp.goose.shooChaseLeft = 0;
  sceneApp.goose.nestCheckLeft = 0; sceneApp.goose.investigateLeft = 0; sceneApp.goose.koLeft = 0; sceneApp.goose.koWakeLeft = 0;
  sceneApp.scientists[0].x = 465; sceneApp.scientists[0].y = 240; sceneApp.scientists[0].mode = 'lure'; sceneApp.scientists[0].koLeft = 0; sceneApp.scientists[0].fleeCooldown = 0;
  for (let i = 0; i < 6; i++) { clock += 16.67; step(); if (sceneApp.goose.shooChaseLeft > 0) break; }
  check(sceneApp.goose.shooChaseLeft > 0 && sceneApp.goose.shooAwayX > sceneApp.hand.x && sceneApp.goose.shooAwayX >= sceneApp.goose.x, 'shoo snap-chase hops away from hand rather than across it');

  // 4) Coalesced pointer batch downsampling preserves first, intermediate, and last samples across >8 events.
  sceneApp.phase = 'sneaking'; sceneApp.attemptToken = 'r_sc'; sceneApp.pointerType = 'mouse';
  sceneApp.crossedWatchLine = false; sceneApp.hand.x = 352; sceneApp.hand.y = 500; sceneApp.trajNormalized = [];
  const batch16 = Array.from({ length: 16 }, (_, i) => ({ clientX: 320, clientY: 420 - i * 4, timeStamp: clock + i * 20 }));
  cv.on.pointermove.forEach((fn) => fn({ clientX: 320, clientY: 360, pointerType: 'mouse', pointerId: 1, timeStamp: clock + 300, getCoalescedEvents: () => batch16 }));
  const ys = sceneApp.trajNormalized.map((pt) => pt.y);
  check(
    sceneApp.crossedWatchLine === true &&
    ys.length >= 4 &&
    Math.abs(ys[0] - (420 / 540)) < 0.02 &&
    Math.abs(ys[ys.length - 1] - (360 / 540)) < 0.02 &&
    ys.some((y) => y < (405 / 540) && y > (375 / 540)),
    'coalesced batch preserves first, intermediate, and last samples across >8 events'
  );

  // 5) Edge shoo with hand ABOVE goose head (even by only 6px!) observes a hop strictly away with positive 2D stepDot & separation.
  sceneApp.phase = 'carrying'; sceneApp.pickupPending = false; sceneApp.pickupReacted = true;
  sceneApp.heldEggType = 'golden'; sceneApp.heldEscapeMult = 2.05;
  sceneApp.hand.x = 610; sceneApp.hand.y = 272; sceneApp.alertness = 0.25;
  sceneApp.currentSpeedPx = 0; sceneApp.lastSampleMs = clock - 500;
  sceneApp.goose.x = 618; sceneApp.goose.y = 330; // head ref at y=278, hand at y=272 (6px above refY) near wall x=620!
  sceneApp.goose.shooIdx = 0; sceneApp.goose.shooLeft = 1.5; sceneApp.goose.shooChaseLeft = 0;
  sceneApp.goose.nestCheckLeft = 0; sceneApp.goose.investigateLeft = 0;
  sceneApp.scientists[0].x = 620; sceneApp.scientists[0].y = 300; sceneApp.scientists[0].mode = 'lure'; sceneApp.scientists[0].koLeft = 0;
  const sepBefore = Math.hypot(sceneApp.goose.x - sceneApp.hand.x, (sceneApp.goose.y - 52) - sceneApp.hand.y);
  for (let i = 0; i < 6; i++) { clock += 16.67; step(); if (sceneApp.goose.shooLeft === 0) break; }
  const sepAfter = Math.hypot(sceneApp.goose.shooAwayX - sceneApp.hand.x, (sceneApp.goose.shooAwayY - 52) - sceneApp.hand.y);
  const stepDot = (sceneApp.goose.shooAwayX - sceneApp.goose.x) * (sceneApp.goose.x - sceneApp.hand.x) +
    (sceneApp.goose.shooAwayY - sceneApp.goose.y) * ((sceneApp.goose.y - 52) - sceneApp.hand.y);
  check(sceneApp.goose.shooChaseLeft > 0 && sceneApp.goose.shooAwayY > 330 && sepAfter > sepBefore && stepDot > 0, 'edge shoo with hand above goose head observes hop strictly away with positive 2D dot product');

  // 5b) 1-frame KO-to-wake transition (koLeft===0 && koWasDown===true before koWakeLeft starts) suppresses alertness & bites.
  sceneApp.phase = 'carrying'; sceneApp.hand.x = 352; sceneApp.hand.y = 320;
  sceneApp.alertness = 0.7; sceneApp.currentSpeedPx = 350; sceneApp.lastSampleMs = clock;
  sceneApp.goose.koLeft = 0; sceneApp.goose.koWakeLeft = 0; sceneApp.goose.koWasDown = true;
  clock += 16.67; step();
  check(sceneApp.alertness < 0.7 && sceneApp.phase === 'carrying' && sceneApp.goose.koWakeLeft > 0, '1-frame KO-to-wake transition suppresses alertness climb and enters wake');

  // 6) KO wake preserves koSource through wake animation, clears on restart, and preserves pickupReacted=false if pickupPending.
  sceneApp.phase = 'carrying'; sceneApp.pickupPending = true; sceneApp.pickupReacted = false;
  sceneApp.goose.koLeft = 0; sceneApp.goose.koWasDown = true; sceneApp.goose.koSource = 'free'; sceneApp.goose.koWakeLeft = 0;
  clock += 16.67; step();
  check(sceneApp.goose.koWakeLeft > 0 && sceneApp.goose.koSource === 'free', 'koSource preserved during KO wake animation');
  for (let i = 0; i < 65; i++) { clock += 16.67; step(); if (sceneApp.goose.koWakeLeft <= 0) break; }
  check(sceneApp.goose.koSource === null && sceneApp.pickupReacted === false && sceneApp.wakeGraceAtMs > 0, 'KO wake completion sets wakeGraceAtMs without tripping pickupReacted during pickupPending');
}

{ // tab leave & remount preserves module-level START_CHAIN serialization + restart clears free/expired-paid wake state
  let startResolvers = [];
  let pickupResolvers = [];
  let invoiceResolvers = [];
  let deferPickup = false;
  let customMinRoundtrip = 2000;
  let clock = 1000;
  const calls = [], waits = [], toasts = [];
  const p = page('', {
    performance: { now: () => clock },
    removeEventListener: () => {},
    setTimeout: (fn, ms) => { waits.push({ fn, ms }); return waits.length; },
    clearTimeout: (n) => { if (n) waits[n - 1] = null; },
  });
  p.document.removeEventListener = () => {};
  p.run('base.js'); p.run('faucet-scene.js'); p.run('faucet.js');
  const F = p.window.GOOSE_FAUCET, SC = p.window.GOOSE_FAUCET_SCENE, box = p.document.querySelector('#root'), $ = (s) => p.document.querySelector(s);
  let sceneApp = null;
  SC.mount = (_cv, app) => { sceneApp = app; return new Proxy({}, { get: (_o, k) => () => (k === 'getPickupReactionState' ? { inDelay: false, rampT: 1 } : undefined) }); };
  const call = async (name, args = {}) => {
    calls.push([name, JSON.parse(JSON.stringify(args))]);
    if (name === 'faucet.status') {
      const s = JSON.parse(JSON.stringify(STATUS));
      s.payments_ready = true;
      s.rocket_payments_ready = true;
      s.rocket = {
        available: true, cost_goose: '0.01', max_launches: 2, launches_used: 0, launches_remaining: 2,
        credits_ready: 0, credits_usable: 0, credits_banked: 0, credits_next_round: 0, credits_reorg_pending: 0,
        buyable_remaining: 2, min_confs: 1, pad_broken: false, locked_reason: '', pending_invoice: null,
      };
      s.config = { sensitivity: { min_roundtrip_ms: customMinRoundtrip } };
      return s;
    }
    if (name === 'faucet.attempt.start') return new Promise((r) => startResolvers.push(r));
    if (name === 'faucet.attempt.pickup') {
      if (deferPickup) return new Promise((r) => pickupResolvers.push(r));
      return { egg_type: 'white', escape_mult: 1.12 };
    }
    if (name === 'faucet.rocket.invoice') return new Promise((r) => invoiceResolvers.push(r));
    return {};
  };
  let leaveFn = null;
  const px = { S: { tab: 'faucet', info: { address: ME, faucet: { configured: true, dev: false, payments: true } }, settings: { faucet_seen: true } }, call, esc: String, num: String, shortA: String, ago: String, head: () => '', every: () => {},
    onLeave(fn) { leaveFn = fn; }, openSheet() {}, pullWallet() {}, copyText() {}, toast: (...t) => toasts.push(t.join(' ')), oops() {}, openSend() {}, $, RM: false };
  const mountTab = async () => { box.innerHTML = F.view(px); F.wire(px); await p.settle(5); };
  await mountTab();
  const key = async (k, n = 1, stepMs = 100) => { while (n--) { clock += stepMs; $('#gf-canvas').on.keydown.forEach((fn) => fn({ key: k, preventDefault() {} })); await p.settle(1); } };

  // Start attempt #1, leave Faucet tab while /start is still in flight, remount, and start attempt #2.
  await key('Enter');
  check(calls.filter((c) => c[0] === 'faucet.attempt.start').length === 1, 'first tab mount dispatches /start');
  if (leaveFn) leaveFn();
  await mountTab();
  await key('Enter');
  await p.settle(5);
  check(calls.filter((c) => c[0] === 'faucet.attempt.start').length === 1, 'remounted tab serializes second /start behind in-flight start from prior mount');
  startResolvers.shift()({ started: true, round: 'r_tab1', ko_lucky: false, paid_ko_active: false });
  await p.settle(5);
  check(calls.filter((c) => c[0] === 'faucet.attempt.start').length === 2, 'second /start dispatches cleanly once prior mount start completes');

  // Verify expired-paid KO wake state is cleared on Escape + restart.
  startResolvers.shift()({ started: true, round: 'r_tab2', ko_lucky: false, paid_ko_active: false });
  await p.settle(5);
  sceneApp.goose.koWakeLeft = 0.7; sceneApp.goose.koSource = 'paid'; sceneApp.rocketPaid.koActive = false;
  await key('Escape');
  check(sceneApp.goose.koWakeLeft === 0 && sceneApp.goose.koSource === null, 'disarm clears expired paid-KO wake state');

  // Verify /start resolving right BEFORE egg contact (< 630ms server age) defers /pickup until 630ms server age!
  await key('Enter');
  await key('ArrowUp', 18, 50); // ~900ms climb while /start is still in flight
  startResolvers.shift()({ started: true, round: 'r_quick', ko_lucky: false, paid_ko_active: false });
  await p.settle(5);
  const pickupsBefore = calls.filter((c) => c[0] === 'faucet.attempt.pickup').length;
  await key('ArrowUp', 10, 45); // ~450ms after startResolvedAtMs (< 630ms), upSpan >= 420ms
  check(calls.filter((c) => c[0] === 'faucet.attempt.pickup').length === pickupsBefore, 'pickup defers even when /start resolved shortly before egg contact');
  const due = waits.map((w, i) => [w, i]).filter(([w]) => w);
  for (const [w, i] of due) { waits[i] = null; clock += w.ms; w.fn(); }
  await p.settle(5);
  check(calls.filter((c) => c[0] === 'faucet.attempt.pickup').length === pickupsBefore + 1, 'deferred pickup fires once 630ms server climb age clears');

  // Verify live claim with >2750ms client-vs-server timestamp skew disarms cleanly instead of triggering a server bite.
  const claimsBefore = calls.filter((c) => c[0] === 'faucet.attempt.claim').length;
  sceneApp.mode = 'live';
  sceneApp.phase = 'carrying';
  sceneApp.pickupDone = true;
  sceneApp.attemptToken = 'r_skew';
  sceneApp.sneakStartMs = clock - 5000;
  sceneApp.startResolvedAtMs = clock - 1500; // 3500ms skew (> 2750ms limit)
  sceneApp.trajNormalized = [
    { x: 0.5, y: 0.85, t: 0 },
    { x: 0.5, y: 0.242, t: 2500 },
    { x: 0.5, y: 0.78, t: 4900 },
  ];
  sceneApp.hand.x = 352; sceneApp.hand.y = 460;
  await key('ArrowDown', 3, 20); // enter Start Here pad
  await p.settle(5);
  check(
    calls.filter((c) => c[0] === 'faucet.attempt.claim').length === claimsBefore && sceneApp.phase === 'ready',
    'skewed live claim disarms cleanly before calling faucet.attempt.claim'
  );
  check(toasts.at(-1).startsWith('Sneak cancelled ' + TOO_SLOW), 'and says the faucet was too slow');

  // Verify delayed /pickup on a fast KO return (claimQueued at t=1300ms, /pickup resolves at t=2400ms so needMs===0!)
  // still appends the final pad timestamp so client_span_ms >= 2050ms instead of failing server 1500ms floor.
  deferPickup = true;
  await key('Enter');
  startResolvers.shift()({ started: true, round: 'r_ko_fast', ko_lucky: false, paid_ko_active: true, ko_remaining_secs: 9 });
  await p.settle(5);
  sceneApp.mode = 'live';
  sceneApp.goose.koLeft = 9;
  sceneApp.koOccurredThisAttempt = true;
  await key('ArrowUp', 30, 22); // reach egg at ~660ms
  const duePick = waits.map((w, i) => [w, i]).filter(([w]) => w);
  for (const [w, i] of duePick) { waits[i] = null; clock += w.ms; w.fn(); }
  await p.settle(5);
  await key('ArrowDown', 30, 20); // return into Start Here pad at ~1300ms while /pickup is still pending -> claimQueued!
  check(sceneApp.phase === 'grabbed' && Boolean(sceneApp.claimQueued), 'fast KO return queues claim while /pickup is still in flight');
  clock += 1200; // /pickup finally resolves at ~2500ms (needMs === 0, last recorded point still ~1300ms!)
  pickupResolvers.shift()({ egg_type: 'white', escape_mult: 1.12 });
  await p.settle(5);
  const koClaims = calls.filter((c) => c[0] === 'faucet.attempt.claim' && c[1].round === 'r_ko_fast');
  const koTraj = koClaims.length ? koClaims[0][1].trajectory : [];
  check(
    koTraj.length >= 4 && (koTraj[koTraj.length - 1].t - koTraj[0].t) >= 2050,
    'fast KO return after delayed /pickup appends final pad timestamp even when needMs===0'
  );
  deferPickup = false;

  // Verify custom non-default min_roundtrip_ms=5000 waits the full remainder (>2500ms) instead of submitting prematurely!
  customMinRoundtrip = 5000;
  if (leaveFn) leaveFn();
  await mountTab();
  await key('Enter');
  startResolvers.shift()({ started: true, round: 'r_min5k', ko_lucky: false, paid_ko_active: true, ko_remaining_secs: 9 });
  await p.settle(5);
  sceneApp.mode = 'live';
  sceneApp.goose.koLeft = 9;
  sceneApp.koOccurredThisAttempt = true;
  await key('ArrowUp', 30, 40);   // ~1200ms climb
  await key('ArrowDown', 30, 40); // ~2400ms return (needMs = 2680ms > 2500ms!)
  await p.settle(5);
  check(
    calls.filter((c) => c[0] === 'faucet.attempt.claim' && c[1].round === 'r_min5k').length === 0,
    'custom min_roundtrip_ms=5000 does not submit prematurely at 2400ms'
  );
  const due5k = waits.map((w, i) => [w, i]).filter(([w]) => w && w.ms >= 2000);
  for (const [w, i] of due5k) { waits[i] = null; clock += w.ms; w.fn(); }
  await p.settle(5);
  const c5k = calls.filter((c) => c[0] === 'faucet.attempt.claim' && c[1].round === 'r_min5k');
  const t5k = c5k.length ? c5k[0][1].trajectory : [];
  check(
    c5k.length === 1 && t5k.length >= 2 && (t5k[t5k.length - 1].t - t5k[0].t) >= 5050,
    'custom min_roundtrip_ms=5000 submits cleanly after waiting full remainder'
  );

  // Verify non-KO custom min_roundtrip_ms=5000 honors per-leg climb (1400ms) and return (1400ms) floors!
  // (a) Slow climb + quick return settles return leg to >= 1490ms instead of biting at 1095ms:
  if (leaveFn) leaveFn();
  await mountTab();
  await key('Enter');
  startResolvers.shift()({ started: true, round: 'r_m2_ret', ko_lucky: false, paid_ko_active: false });
  await p.settle(5);
  await key('ArrowUp', 28, 180); // ~5040ms climb
  await key('ArrowDown', 24, 40); // ~960ms quick return (< 1400ms server floor)
  await p.settle(5);
  check(
    calls.filter((c) => c[0] === 'faucet.attempt.claim' && c[1].round === 'r_m2_ret').length === 0,
    'non-KO min_roundtrip_ms=5000 holds short return in pad instead of submitting at 1095ms'
  );
  for (const [w, i] of waits.map((w, i) => [w, i]).filter(([w]) => w)) { waits[i] = null; clock += w.ms; w.fn(); }
  await p.settle(5);
  const cM2 = calls.filter((c) => c[0] === 'faucet.attempt.claim' && c[1].round === 'r_m2_ret');
  const tM2 = cM2.length ? cM2[0][1].trajectory : [];
  let apexM2 = 0, bestM2 = Infinity;
  for (let i = 0; i < tM2.length; i++) {
    const d = Math.hypot(tM2[i].x - 0.5, tM2[i].y - 0.242);
    if (d < bestM2) { bestM2 = d; apexM2 = i; }
  }
  check(
    cM2.length === 1 && tM2.length >= 6 && (tM2[tM2.length - 1].t - tM2[apexM2].t) >= 1480,
    'non-KO min_roundtrip_ms=5000 settles return leg >= 1480ms before claiming'
  );

  // (b) Delayed /start during non-KO climb with min_roundtrip_ms=5000 waits until >= 1470ms server climb age:
  if (leaveFn) leaveFn();
  await mountTab();
  await key('Enter');
  await key('ArrowUp', 22, 80); // 1760ms climb before /start resolves
  const m2StartResolvedAt = clock;
  startResolvers.shift()({ started: true, round: 'r_m2_late', ko_lucky: false, paid_ko_active: false });
  await p.settle(5);
  await key('ArrowUp', 6, 80); // egg contact at 480ms server age (< 1470ms)
  check(
    calls.filter((c) => c[0] === 'faucet.attempt.pickup' && c[1].round === 'r_m2_late').length === 0,
    'non-KO min_roundtrip_ms=5000 delayed-start pickup waits past 620ms for 1470ms climb floor'
  );
  for (const [w, i] of waits.map((w, i) => [w, i]).filter(([w]) => w)) { waits[i] = null; clock += w.ms; w.fn(); }
  await p.settle(5);
  check(
    calls.filter((c) => c[0] === 'faucet.attempt.pickup' && c[1].round === 'r_m2_late').length === 1
      && (clock - m2StartResolvedAt) >= 1470,
    'non-KO min_roundtrip_ms=5000 delayed-start pickup dispatches once >= 1470ms server age clears'
  );

  // (c) Non-KO climb shorter than 0.75 * srv_min_climb (1050ms at 5000ms) disarms cleanly without sending /pickup:
  if (leaveFn) leaveFn();
  await mountTab();
  await key('Enter');
  startResolvers.shift()({ started: true, round: 'r_m2_short', ko_lucky: false, paid_ko_active: false });
  await p.settle(5);
  await key('ArrowUp', 28, 36); // ~1000ms total (~820ms above watch line < 1050ms)
  await p.settle(5);
  check(
    calls.filter((c) => c[0] === 'faucet.attempt.pickup' && c[1].round === 'r_m2_short').length === 0
      && calls.filter((c) => c[0] === 'faucet.attempt.bite' && c[1].round === 'r_m2_short').length === 0
      && sceneApp.phase === 'ready',
    'non-KO climb below 0.75 * srv_min_climb disarms cleanly instead of triggering a server bite'
  );

  // (d) Paid-KO 150s grant caps visual koLeft to 10s (matching web parity) while preserving full 150s grant eligibility:
  if (leaveFn) leaveFn();
  await mountTab();
  await key('Enter');
  startResolvers.shift()({ started: true, round: 'r_ko150', ko_lucky: true, paid_ko_active: true, ko_remaining_secs: 150 });
  await p.settle(5);
  check(sceneApp.goose.koLeft === 10, 'paid-KO 150s server grant caps visual goose koLeft to 10s on desktop');
  await key('Escape');

  // (e) Paid-KO grant expiring mid-attempt (ko_remaining_secs=5.1) enforces ordinary non-KO return floors
  // at both min_roundtrip_ms=5000 and min_roundtrip_ms=2000 and sends goose_ko=false!
  for (const [minRt, minRetExpected] of [[5000, 1480], [2000, 1090]]) {
    customMinRoundtrip = minRt;
    if (leaveFn) leaveFn();
    await mountTab();
    await key('Enter');
    startResolvers.shift()({ started: true, round: `r_m3_${minRt}`, ko_lucky: true, paid_ko_active: true, ko_remaining_secs: 5.1 });
    await p.settle(5);
    await key('ArrowUp', 28, 180);   // ~5040ms climb (near/past 5.1s grant)
    await key('ArrowDown', 23, 40);  // ~920ms return (total ~5960ms > 5.1s paid grant expiry)
    await p.settle(5);
    for (const [w, i] of waits.map((w, i) => [w, i]).filter(([w]) => w)) { waits[i] = null; clock += w.ms; w.fn(); }
    await p.settle(5);
    const cm3 = calls.filter((c) => c[0] === 'faucet.attempt.claim' && c[1].round === `r_m3_${minRt}`);
    const tm3 = cm3.length ? cm3[0][1].trajectory : [];
    let apexM3 = 0, bestM3 = Infinity;
    for (let i = 0; i < tm3.length; i++) {
      const d = Math.hypot(tm3[i].x - 0.5, tm3[i].y - 0.242);
      if (d < bestM3) { bestM3 = d; apexM3 = i; }
    }
    check(
      cm3.length === 1 && cm3[0][1].goose_ko === false && tm3.length >= 6 && (tm3[tm3.length - 1].t - tm3[apexM3].t) >= minRetExpected,
      `expired paid-KO grant (5.1s) at min_roundtrip_ms=${minRt} settles return >= ${minRetExpected}ms and sends goose_ko=false`
    );
  }

  // (f) Late timer callback flipping paid-KO -> non-KO re-settles to ordinary return floor instead of biting:
  customMinRoundtrip = 2000;
  if (leaveFn) leaveFn();
  await mountTab();
  await key('Enter');
  startResolvers.shift()({ started: true, round: 'r_m3_lag', ko_lucky: true, paid_ko_active: true, ko_remaining_secs: 3.3 });
  await p.settle(5);
  await key('ArrowUp', 28, 50);
  await key('ArrowDown', 23, 35);
  await p.settle(5);
  for (let pass = 0; pass < 4; pass++) {
    const idx = waits.findIndex((w) => w && w.ms < 1500);
    if (idx < 0) break;
    const w = waits[idx]; waits[idx] = null;
    clock += w.ms + (pass === 0 ? 80 : 0); // 80ms late callback on first wait pushes past 3.3s - 1s margin!
    w.fn();
    await p.settle(5);
  }
  const cLag = calls.filter((c) => c[0] === 'faucet.attempt.claim' && c[1].round === 'r_m3_lag');
  const tLag = cLag.length ? cLag[0][1].trajectory : [];
  let apexLag = 0, bestLag = Infinity;
  for (let i = 0; i < tLag.length; i++) {
    const d = Math.hypot(tLag[i].x - 0.5, tLag[i].y - 0.242);
    if (d < bestLag) { bestLag = d; apexLag = i; }
  }
  check(
    cLag.length === 1 && cLag[0][1].goose_ko === false && tLag.length >= 6 && (tLag[tLag.length - 1].t - tLag[apexLag].t) >= 1090,
    'late claim timer flipping paid-KO -> non-KO re-waits for 1095ms ordinary return floor'
  );

  // (g) Fast return during visual KO whose paid grant expires before submission disarms cleanly (no doomed server bite):
  customMinRoundtrip = 2000;
  if (leaveFn) leaveFn();
  await mountTab();
  await key('Enter');
  startResolvers.shift()({ started: true, round: 'r_m3_fast_ko', ko_lucky: true, paid_ko_active: true, ko_remaining_secs: 4.9 });
  await p.settle(5);
  await key('ArrowUp', 28, 150);
  await key('ArrowDown', 23, 14); // fast return during visual KO (> non-KO peak speed)
  await p.settle(5);
  check(
    calls.filter((c) => c[0] === 'faucet.attempt.claim' && c[1].round === 'r_m3_fast_ko').length === 0
      && sceneApp.phase === 'ready',
    'fast KO return after paid-KO grant expiry disarms cleanly instead of triggering a server bite'
  );

  // (h) Fast climb during active visual KO while /start is still pending and expires before /start resolves:
  // koMovementBypassed must survive /start clearing koOccurredThisAttempt so pickup disarms cleanly!
  customMinRoundtrip = 2000;
  if (leaveFn) leaveFn();
  await mountTab();
  sceneApp.rocketPaid.koActive = true;
  sceneApp.rocketPaid.koExpiredLocal = false;
  sceneApp.rocketPaid.koUntilPerfMs = clock + 900;
  sceneApp.goose.koLeft = 0.9;
  sceneApp.goose.koSource = 'paid';
  await key('Enter');
  await key('ArrowUp', 14, 14);
  await key('ArrowUp', 14, 35); // fast KO-protected climb completes while /start is still pending
  sceneApp.rocketPaid.koActive = false;
  sceneApp.rocketPaid.koExpiredLocal = true;
  sceneApp.goose.koLeft = 0;
  clock += 320;
  startResolvers.shift()({ started: true, round: 'r_m3_late_ko', ko_lucky: true, paid_ko_active: true, ko_remaining_secs: 0.8 });
  await p.settle(5);
  for (const [w, i] of waits.map((w, i) => [w, i]).filter(([w]) => w && w.ms < 1500)) { waits[i] = null; clock += w.ms; w.fn(); }
  await p.settle(5);
  check(
    calls.filter((c) => c[0] === 'faucet.attempt.pickup' && c[1].round === 'r_m3_late_ko').length === 0
      && sceneApp.phase === 'ready',
    'fast climb during visual KO with delayed /start expiry disarms cleanly without sending /pickup'
  );

  customMinRoundtrip = 2000;

  // Verify leaving & remounting Faucet tab while faucet.rocket.invoice is in flight blocks overlapping creation!
  const clickEl = (node) => node && node.on && node.on.click && node.on.click.forEach((fn) => fn());
  if (leaveFn) leaveFn();
  await mountTab();
  clickEl($('#gf-rk-buy'));
  await p.settle(2);
  clickEl($('[data-gfqty="1"]'));
  await p.settle(2);
  clickEl($('#gf-mk-inv'));
  await p.settle(3);
  check(calls.filter((c) => c[0] === 'faucet.rocket.invoice').length === 1, 'first rocket invoice create dispatched');
  if (leaveFn) leaveFn();
  await mountTab();
  const buyBtn2 = $('#gf-rk-buy');
  check(buyBtn2 && buyBtn2.disabled === true, 'remounted tab keeps buy control disabled while invoice creation is in flight');
  invoiceResolvers.shift()({ invoice: 'inv_m1', quantity: 1, amount_goose: '0.01', expires_in_secs: 600, min_confs: 1 });
  await p.settle(5);
  check(calls.filter((c) => c[0] === 'faucet.rocket.invoice').length === 1, 'remounted tab never dispatches overlapping rocket invoice create');
}

console.log(`faucet screen: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
