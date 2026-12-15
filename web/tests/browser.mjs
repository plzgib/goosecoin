// The web wallet in a real browser (Chromium through Playwright) against a local rehearsal node: make a wallet on the
// setup screens, get GOOSE by mining to it, send some, see it land, lock and unlock, save a key file copy, and check
// that nothing secret reaches localStorage and that the page breaks no Content-Security-Policy rule.
//
//   node web/tests/browser.mjs PAGE_URL NODE_URL NODE_COMMAND...
//
// PAGE_URL serves a build made with web/build.py --net rehearsal --chain-id ... --node NODE_URL. NODE_COMMAND starts a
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
  // the page asks the node before the test starts it: a refused connection is expected, nothing else is
  page.on('console', (m) => { if (m.type() === 'error' && !m.text().includes('ERR_CONNECTION_REFUSED')) problems.push(m.text()); });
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
  check(JSON.stringify(tabs) === '["wallet","settings"]', 'tabs on the web: ' + tabs.join(', '));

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
