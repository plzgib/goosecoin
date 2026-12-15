// The web wallet in a real browser (Chromium through Playwright) against a local rehearsal node: make a wallet on the
// setup screens, get GOOSE by mining to it, send some, see it land, find it in the Explorer, look at the Pool and
// Leaderboard tabs, sign and check a message, lock and unlock, save a key file copy, and check that nothing secret
// reaches localStorage and that the page breaks no Content-Security-Policy rule. Start the node as a goose pool
// (--pool-name, --pool-operator) so the Pool tab has numbers.
//
//   node web/tests/browser.mjs PAGE_URL NODE_URL NODE_COMMAND...
//
// PAGE_URL serves a build made with web/build.py --net rehearsal --chain-id ... --genesis-time ... --node NODE_URL. NODE_COMMAND starts a
// goosenode for that rehearsal; "{MINE}" in it becomes the new wallet's address in hex. Never run it on goosecoin-main.
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
const { chromium } = createRequire(import.meta.url)('playwright');
import * as W from '../src/wallet-core.js';

const [pageUrl, nodeUrl, ...nodeCmd] = process.argv.slice(2);
if (!nodeCmd.length) { console.error('usage: node web/tests/browser.mjs PAGE_URL NODE_URL NODE_COMMAND...'); process.exit(2); }
const PW = 'correct horse battery staple';
let ok = 0, bad = 0, node = null;
const check = (cond, what) => { if (cond) { ok++; console.log('ok  ', what); } else { bad++; console.error('FAIL', what); } };
const wait = async (fn, ms, what) => {
  const end = Date.now() + ms;
  for (;;) { try { const v = await fn(); if (v) return v; } catch { /* again */ } if (Date.now() > end) throw new Error('timed out: ' + what); await new Promise((r) => setTimeout(r, 1000)); }
};

const browser = await chromium.launch();
try {
  const page = await (await browser.newContext({ acceptDownloads: true })).newPage();
  const problems = [];
  // the page asks the node before the test starts it: a refused connection is expected
  // the browser also logs every 404 the node gives (a block above the tip, a pool page it does not have yet): an answer, not a fault
  page.on('console', (m) => { if (m.type() === 'error' && !/ERR_CONNECTION_REFUSED|status of 404/.test(m.text())) problems.push(m.text()); });
  page.on('pageerror', (e) => problems.push(String(e)));
  const call = (name, args = {}) => page.evaluate(([n, a]) => window.goose.call(n, a), [name, args]);

  // ---- setup screens: a new wallet with a password, the words written down and checked
  await page.goto(pageUrl);
  await page.click('[data-act="g-new"]');
  check(!(await page.isVisible('[data-act="g-skip"]')), 'no "go on without a password" on the web');
  await page.fill('#g-pw', 'short');
  await page.fill('#g-pw2', 'short');
  await page.click('#g-go');
  check((await page.textContent('#g-err')).includes('10'), 'a short password is refused');
  await page.fill('#g-pw', PW);
  await page.fill('#g-pw2', PW);
  await page.click('#g-go');
  await page.waitForSelector('[data-act="g-wrote"]', { timeout: 60000 });
  const words = (await page.$$eval('.gate-in ol li', (li) => li.map((x) => x.textContent.trim().split(/\s+/).pop())));
  check(words.length === 24, '24 words shown');
  await page.click('[data-act="g-wrote"]');
  const asked = await page.$$eval('.gate-in label.lab', (l) => l.map((x) => +x.textContent.replace(/\D/g, '')));
  await page.fill('#g-c1', words[asked[0] - 1]);
  await page.fill('#g-c2', words[asked[1] - 1]);
  await page.click('.gate-in .btn.go');
  await page.waitForSelector('#w-bal', { timeout: 30000 });
  const info = await call('app.info');
  check(info.wallet === 'open' && info.address.startsWith('goose1') && info.protected, 'the wallet is open');
  check(W.keysFromWords(W.fromWords(words.join(' '))).address === info.address, 'the words give the address');
  const tabs = await page.$$eval('#rail .nav', (n) => n.filter((x) => getComputedStyle(x).display !== 'none').map((x) => x.dataset.tab));
  check(JSON.stringify(tabs) === '["wallet","pool","leaderboard","explorer","settings"]', 'tabs on the web: ' + tabs.join(', '));

  // ---- nothing secret in the browser's storage: only the sealed key file
  const stored = await page.evaluate(() => Object.keys(localStorage).map((k) => [k, localStorage.getItem(k)]));
  const all = JSON.stringify(stored);
  check(!all.includes(PW) && !words.slice(0, 3).every((w) => all.includes(` ${w} `)), 'no password or words in localStorage');
  check(JSON.parse(stored.find(([k]) => k.endsWith('/keyfile'))[1]).protected === true, 'the key file is sealed');

  // ---- mine to it, then send
  const hexAddr = W.hex(W.decodeAddress(info.address));
  node = spawn(nodeCmd[0], nodeCmd.slice(1).map((a) => a.replace('{MINE}', hexAddr)), { stdio: 'ignore' });
  const bal = await wait(async () => { const b = await call('wallet.balance'); return BigInt(b.balance_base) > 10n ** 8n && b; }, 600000, 'GOOSE from mining');
  check(bal.source === 'reported by the pool', `balance ${bal.balance_goose} GOOSE at height ${bal.height}`);
  await page.waitForFunction(() => document.querySelector('[data-b="bal-i"]').textContent.trim() !== '0', null, { timeout: 40000 });
  check(true, 'the Wallet tab shows the balance');
  const to = W.keysFromSecret(W.random(32)).address;   // a fresh address each run
  const q = await call('wallet.quote', { to, amount: '0.5' });
  check(q.enough === true && q.total_goose === (0.5 + Number(q.fee_goose)).toString(), `quote 0.5 + fee ${q.fee_goose}`);
  let own = '';
  try { await call('wallet.quote', { to: info.address, amount: '1' }); } catch (e) { own = e.message; }
  check(own.includes('own address'), 'a send to yourself is refused');
  const s = await call('wallet.send', { to, amount: '0.5' });
  check(/^[0-9a-f]{64}$/.test(s.id) && s.status === 'on its way' && s.warnings.length === 0, 'send taken by the node: ' + s.id);
  // a second send right behind the first (the first is on its way, shown by the node): the next number
  const s2 = await call('wallet.send', { to, amount: '0.25' });
  check(s2.id !== s.id && s2.warnings.length === 0, 'a second send behind the first: ' + s2.id);
  const st = await wait(async () => { const r = await fetch(`${nodeUrl}/api/tx?id=${s.id}`).then((x) => x.json()); return r.status === 'mined' && r; }, 600000, 'the send in a block');
  check(true, `in block ${st.height}`);
  await wait(async () => (await fetch(`${nodeUrl}/api/tx?id=${s2.id}`).then((x) => x.json())).status === 'mined', 600000, 'the second send in a block');
  check(true, 'the second send is in a block too');
  const act = await wait(async () => { const a = await call('wallet.activity'); return a.items.every((x) => x.status.startsWith('in block')) && a; }, 90000, 'activity lines');
  check(act.items.length === 2 && act.items[1].kind === 'sent' && act.items[1].amount_goose === '0.5', 'activity: ' + act.items.map((x) => x.status).join(', '));
  const toBal = await fetch(`${nodeUrl}/api/account?addr=${W.hex(W.decodeAddress(to))}`).then((x) => x.json());
  check(toBal.balance === '75000000', 'the other address holds 0.75 GOOSE');

  // ---- the Explorer: the node's own blocks, checked in the page, and the send found by its id
  const shot = (name) => page.screenshot({ path: `${process.env.SHOTS || '/tmp'}/web-${name}.png`, fullPage: true });
  const list = await call('chain.blocks', { count: 5 });
  const tip = list.blocks[0];
  const nodeTip = await fetch(`${nodeUrl}/api/block?height=${tip.height}`).then((x) => x.json());
  check(list.blocks.length === Math.min(5, tip.height + 1) && tip.id === nodeTip.id && list.next_before === list.blocks[list.blocks.length - 1].height, `chain.blocks: ${list.blocks.length} from ${tip.height}`);
  const blk = await call('chain.block', { height: Number(st.height) });
  check(blk.txs.some((t) => t.id === s.id && t.kind === 'send' && t.amount_goose === '0.5' && t.to === to), 'chain.block holds the send');
  check((await call('chain.block', { id: blk.id })).height === blk.height, 'chain.block by id');
  const tx = await call('chain.tx', { id: s.id });
  check(tx.status === 'mined' && tx.from === info.address && tx.confirmations >= 1 && tx.block === blk.id, 'chain.tx: mined, from this wallet');
  check((await call('chain.tx', { id: 'ab'.repeat(32) })).status === 'unknown', 'chain.tx: an unknown id');
  const g = await call('chain.block', { height: 0 });
  check(g.miner === null && g.txs.length === 0 && g.height === 0, 'the first block');
  let none = '';
  try { await call('chain.block', { height: tip.height + 1000 }); } catch (e) { none = e.message; }
  check(none.includes('No such block on the chain.'), 'a block above the tip');
  await page.goto(pageUrl + '#explorer');
  await page.waitForFunction(() => /\d/.test(document.querySelector('.page')?.textContent || ''), null, { timeout: 30000 });
  await page.waitForTimeout(3000);
  await shot('explorer');
  await page.goto(pageUrl + '#explorer/tx/' + s.id);
  await page.waitForFunction((t) => document.body.textContent.includes(t.slice(0, 12)), to, { timeout: 30000 });
  check(true, 'the Explorer shows the send and its address');
  await shot('explorer-send');

  // ---- the Pool and Leaderboard tabs: the pool's own numbers through the page
  const ps = await call('pool.stats');
  check(typeof ps.hashrate === 'number' && Array.isArray(ps.list) && Array.isArray(ps.hours), `pool.stats: ${ps.miners} miners, ${ps.blocks_found} blocks`);
  const pt = await call('pool.team');
  check(typeof pt.ready === 'boolean', 'pool.team answers (ready ' + pt.ready + ')');
  const pg = await call('pool.science');
  check(typeof pg.ready === 'boolean', 'pool.science answers (ready ' + pg.ready + ')');
  await page.goto(pageUrl + '#pool');
  await page.waitForSelector('#pStrip .sc', { timeout: 30000 });
  const pcThings = await page.$$eval('.plink, a[href="#science"], a[href="#mine"], #pStrip .sc.me, #pSciStrip .sc.sci, #pGpu, #pTasks',
    (els) => els.filter((e) => e.getClientRects().length > 0).map((e) => e.id || e.className || e.getAttribute('href')));
  check(pcThings.length === 0, 'the Pool tab shows nothing about this PC' + (pcThings.length ? ': ' + pcThings.join(', ') : ''));
  await page.waitForTimeout(2000);
  await shot('pool');
  await page.goto(pageUrl + '#leaderboard');
  await page.waitForTimeout(3000);
  await shot('leaderboard');

  // ---- signed messages: made in the page with the open wallet, checked in the page
  const m = await call('message.sign', { text: 'web wallet check 42' });
  check(m.address === info.address && W.verifyMessage(m.proof).address === info.address, 'a signed message checks (also outside the page)');
  const mv = await call('message.verify', { proof: 'pasted:\r\n' + m.proof.replace(/\n/g, '\r\n') });
  check(mv.mine === true && mv.message === 'web wallet check 42', 'message.verify: this wallet, this text');
  let refused = '';
  try { await call('message.verify', { proof: m.proof.replace('check 42', 'check 43') }); } catch (e) { refused = e.message; }
  check(refused.includes('does not match'), 'a changed message is refused');
  await page.goto(pageUrl + '#settings');
  await page.waitForSelector('[data-act="msg-sign"]');
  await page.click('[data-act="msg-sign"]');
  await page.fill('#m-text', 'signed on the screen');
  await page.click('#m-go');
  await page.waitForSelector('#m-proof', { timeout: 30000 });
  const onScreen = await page.textContent('#m-proof');
  check(W.verifyMessage(onScreen).message === 'signed on the screen', 'the Sign sheet makes a good proof');
  await shot('message');
  await page.click('.sheet [data-act="close"]');
  await page.click('[data-act="msg-check"]');
  await page.fill('#v-proof', onScreen);
  await page.click('#v-go');
  await page.waitForSelector('.sheet .hint.ok', { timeout: 30000 });
  check(await page.isVisible('.sheet .chip.m'), 'the Check sheet says it is this wallet');
  await page.click('.sheet [data-act="close"].btn');

  // ---- a key file copy downloads
  await page.goto(pageUrl + '#settings');
  await page.waitForSelector('[data-act="kf-save"]');
  await page.click('[data-act="kf-save"]');
  const [dl] = await Promise.all([page.waitForEvent('download'), page.click('[data-act="kf-go"]')]);
  check(/^goose3-key-copy-[a-z0-9]{8}\.key$/.test(dl.suggestedFilename()), 'key file copy: ' + dl.suggestedFilename());

  // ---- lock, reload, unlock (a wrong password first)
  await call('wallet.lock');
  await page.goto(pageUrl);
  await page.reload();
  await page.waitForSelector('#u-pw');
  await page.fill('#u-pw', PW + 'x');
  await page.click('.gate-in .btn.go');
  await page.waitForFunction(() => document.querySelector('#g-err').textContent.length > 0, null, { timeout: 60000 });
  check((await page.textContent('#g-err')).includes('wrong password'), 'a wrong password is refused');
  await page.fill('#u-pw', PW);
  await page.click('.gate-in .btn.go');
  await page.waitForSelector('#w-bal', { timeout: 60000 });
  check((await call('app.info')).wallet === 'open', 'unlocked after a reload');
  check(problems.length === 0, 'no console errors or CSP refusals' + (problems.length ? ': ' + problems.join(' | ') : ''));
  await page.screenshot({ path: process.env.SHOT || '/tmp/web-wallet.png' });
} catch (e) {
  bad++;
  console.error('FAIL', e.message);
} finally {
  await browser.close();
  if (node) node.kill();
}
console.log(`web wallet in a browser: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
