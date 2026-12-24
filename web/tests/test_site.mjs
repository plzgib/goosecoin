// The website's explorer page (web/build.py --explorer): built, then run as it is over a made-up node, in a tiny page (dom.mjs).
//
//   sh web/tests/run.sh
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runInThisContext } from 'node:vm';
import { gzipSync } from 'node:zlib';
import { page, UI } from './dom.mjs';
import { blockMaker } from './blocks.mjs';
import * as W from '../src/wallet-core.js';
import { readBlock } from '../src/reads.js';

const HERE = dirname(fileURLToPath(import.meta.url)), NODE = 'https://node.test', SERVER = 'https://explorer.test';
const REAL = JSON.parse(readFileSync(join(HERE, 'vectors', 'explorer.json'), 'utf8'));   // an explorer server's own answers
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };

// ---- the build: the same twice, only the page's own files, and the style rules the screens need, all inside .goose-ex
const tmp = mkdtempSync(join(tmpdir(), 'goose-site-')), out = join(tmp, 'app');
process.on('exit', () => rmSync(tmp, { recursive: true }));
writeFileSync(join(tmp, 'package.json'), '{"type":"module"}');
const build = (to, ...more) => execFileSync('python3', [join(HERE, '..', 'build.py'), '--explorer', '--node', NODE, '--explorer-server', SERVER, '--out', to, ...more]);
const files = (dir) => readdirSync(dir, { recursive: true, withFileTypes: true }).filter((f) => f.isFile()).map((f) => join(f.parentPath ?? f.path, f.name).slice(dir.length + 1)).sort();
const read = (f, dir = out) => readFileSync(join(dir, f), 'utf8');
build(out); build(join(tmp, 'again'));
const made = files(out);
check(made.join() === files(join(tmp, 'again')).join() && made.every((f) => read(f) === read(f, join(tmp, 'again'))), 'two builds are the same');
check(read('SHA256SUMS') === made.filter((f) => f !== 'SHA256SUMS' && f !== '.goose-web-build').map((f) => `${createHash('sha256').update(readFileSync(join(out, f))).digest('hex')}  ${f}\n`).join(''), 'every file and its SHA-256');
check(/--explorer needs --out/.test(spawnSync('python3', [join(HERE, '..', 'build.py'), '--explorer'], { encoding: 'utf8' }).stderr), 'the folder is named, never guessed');
check(!made.some((f) => /wallet-core|goose-web\.js|app\.js|argon2|bip39|lang/.test(f)), 'no wallet in it: ' + made);
check(/^commit +([0-9a-f]{40}|unknown)/m.test(read('BUILT.txt')) && read('BUILT.txt').includes(`python3 web/build.py --explorer --node ${NODE} --explorer-server ${SERVER} --out`), 'the note says how it was built');
const rules = read('screens.css').replace(/@media[^{]*\{/g, '').match(/[^{}]+(?=\{)/g).flatMap((s) => s.split(/,(?![^(]*\))/)).map((s) => s.trim());
check(rules.length > 100 && rules.every((s) => /^\.goose-ex( |$)/.test(s)), 'every style rule stays inside .goose-ex');
const wanted = readFileSync(join(UI, 'app.css'), 'utf8').replace(/\/\*[^]*?\*\//g, '').match(/[^{};]+(?=\{)/g).flatMap((s) => s.split(/,(?![^(]*\))/)).map((s) => s.trim()).filter((s) => /^[.#](ex-|ex$|chart|proof-ask|qr$)/.test(s));
check(wanted.length > 60 && wanted.every((s) => rules.includes('.goose-ex ' + s)), 'and none of the Explorer\'s is missing: ' + wanted.filter((s) => !rules.includes('.goose-ex ' + s)));

// what the first view loads: the page's two scripts, its style sheet and every module that is imported at once
const first = new Set(['screens.js', 'screens.css']);
(function add(f) { if (first.has(f)) return; first.add(f); for (const [, to] of read(f).matchAll(/^(?:import|export)\b[^;'"]*\bfrom '([^']+)'/gm)) add(normalize(join(dirname(f), to))); })('site.js');
const kb = (list) => Math.round(list.reduce((n, f) => n + gzipSync(read(f)).length, 0) / 1024);
check(!first.has('message.js') && kb([...first]) < 80, `the first view is ${kb([...first])} KB`);

// ---- the node
const make = blockMaker('goosecoin-main'), COIN = 100000000, me = W.keysFromSecret(new Uint8Array(32).fill(1)), g1 = (n) => W.encodeAddress(new Uint8Array(32).fill(n));
const node = { height: 60, down: false, history: null, blocks: new Map(), asked: [] };
const mine = (h) => { const b = make(h, h % 7 === 0 ? [[3, 2, COIN + h], [2, 4, 2 * COIN]] : []); node.blocks.set(h, { ...b, txs: readBlock('goosecoin-main', W.unhex(b.block)).txs.map((t) => t.id) }); };
for (let h = 1; h <= node.height; h++) mine(h);
const TX = node.blocks.get(56).txs[0], ID = node.blocks.get(56).id;
const [, CHAIN] = /"chainId": "([0-9a-f]{64})"/.exec(read('net.js'));
function answer(url) {
  const u = new URL(url), q = u.searchParams; node.asked.push(url);
  if (node.down) throw new TypeError('no network');
  const at = q.has('height') ? node.blocks.get(+q.get('height')) : [...node.blocks.values()].find((b) => b.id === q.get('id'));
  if (u.pathname === '/api/status') { const mined = 2n * BigInt(COIN) * BigInt(node.height); return { height: String(node.height), time: '1800000000', chain_id: CHAIN, tip: node.blocks.get(node.height).id, mined: String(mined), next_reward: String((10n ** 15n - mined) / 4549684n) }; }
  if (u.pathname === '/api/stats') return { complete: true, mined: '12000000000', burned_all: '300000', circulating: '11999700000', blocks_today: '60', txs_today: '16', sent_today: '4600000000', fees_today: '16000000', burned_today: '4800000' };
  if (u.pathname === '/api/block' && at) return at;
  if (u.pathname === '/api/account') return { balance: '1250000000', nonce: '4', held: [], vesting: [] };
  if (u.pathname === '/api/history' && node.history) return node.history();
  if (u.pathname === '/api/explorer/days') return REAL.days;
  if (u.pathname === '/api/history') return { heights: [...node.blocks.keys()].filter((h) => h % 7 === 0 && h < +(q.get('before') ?? Infinity)).sort((a, b) => b - a).map(String) };
  if (u.pathname === '/api/tx') { const b = [...node.blocks].find(([, x]) => x.txs.includes(q.get('id'))); return b ? { status: 'mined', height: String(b[0]), block: b[1].id, confirmations: '5' } : { status: 'unknown' }; }
  return null;
}

// ---- the browser: a page with the website's <main id="goose-ex">, opened at an old link (the hex form of an address)
let hash = '#/address/' + '02'.repeat(32);
const p = page(), heard = [], timers = [], put = (name, value) => Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
const doc = p.document, main = doc.createElement('main'); main.id = 'goose-ex'; doc.body.append(main);
Object.assign(doc, { title: 'GOOSECOIN Explorer', hidden: false, head: { append(s) { try { runInThisContext(readFileSync(new URL(s.src), 'utf8')); s.onload(); } catch { s.onerror(); } } } });
put('window', globalThis); put('document', doc); put('matchMedia', p.window.matchMedia); put('getSelection', () => ''); put('scrollTo', () => {});
put('location', { get hash() { return hash; }, set hash(h) { h = '#' + h.replace(/^#/, ''); if (h !== hash) { hash = h; heard.forEach((fn) => fn({})); } } });
put('history', { replaceState: (a, b, h) => { hash = h; } });
put('addEventListener', (ev, fn) => { if (ev === 'hashchange') heard.push(fn); });
put('setInterval', (fn, ms) => { timers.push({ fn, ms }); return timers.length; });
put('fetch', async (url) => { const o = answer(url); return o instanceof Response ? o : new Response(JSON.stringify(o ?? { ok: false, error: 'not_found' }), { status: o ? 200 : 404 }); });
const words = [], seen = () => main.textContent.replace(/\s+/g, ' '), $ = (s) => main.querySelector(s);
const settle = async () => { await p.settle(40); words.push(seen()); return seen(); }, go = (h) => { location.hash = h; return settle(); };
const status = () => { timers.find((t) => t.ms === 30000).fn(); return settle(); };

renameSync(join(out, 'message.js'), join(tmp, 'message.js'));   // the proof code is not even there until a proof is checked
runInThisContext(read('screens.js'));
await import(join(out, 'site.js'));
let t = await settle();
check(hash === '#explorer/address/' + g1(2) && t.includes(g1(2)) && /Can be spent ?12\.50/.test(t), 'an old link with a hex address leads to its page: ' + hash);
check(!!$('svg.qr') && main.querySelectorAll('#ex-a-sends tr.click').length === 16, 'with its QR code and its sends');
check(doc.title === g1(2) + ' · GOOSECOIN Explorer', 'the title names what is on show');

// ---- every route draws, and the other old links lead to theirs
t = await go('#/'); check(t.includes('Block 60') && t.includes('Newest blocks') && main.querySelectorAll('#ex-list tr.click').length === 10 && doc.title === 'GOOSECOIN Explorer', 'the overview: ' + t.slice(0, 200));
check(t.includes('Read fromA public nodenode.test') && t.includes('as the public node node.test reports it'), 'it says where it reads');
check(/Mined ?120\.00 GOOSEof 10,000,000/.test(t) && /Next reward ?2\.1979 GOOSE/.test(t) && /Sends today ?16/.test(t) && /Burned today ?0\.04 GOOSE/.test(t), 'and what the node counts: ' + t);
t = await go('#explorer/blocks'); check(t.includes('Blocks 41 to 60'), 'the list of blocks');
t = await go('#explorer/blocks/40'); check(t.includes('Blocks 21 to 40'), 'an older page of it');
t = await go('#/block/56'); check(hash === '#explorer/block/56' && t.includes(ID) && t.includes('2 sends in this block') && t.includes('75.00%') && doc.title.startsWith('Block 56 ·'), 'an old link to a block');
t = await go('#/block/' + ID); check(hash === '#explorer/block/' + ID && t.includes('Block 56'), 'and by its id');
t = await go('#/send/' + TX); check(hash === '#explorer/tx/' + TX && t.includes('In block 56') && t.includes('Place in the block1 of 2'), 'an old link to a send');
t = await go('#/send/' + 'ab'.repeat(32)); check(t.includes('No send with this id'), 'a send the node does not know');
t = await go('#explorer/block/999'); check(t.includes('There is no block 999 yet.') && t.includes('The chain is at block 60.'), 'a block still to come');
t = await go('#explorer/address/goose1xx'); check(t.includes('That is not an address.'), 'not an address');
for (const h of ['#/address/%3Cimg%20src=x%3E', '#explorer/<img src=x>', '#nothing']) { await go(h); check(!$('img') && $('.ex'), 'an odd link draws a page: ' + h); }

t = await go('#explorer/charts'); check(doc.title === 'Charts · GOOSECOIN Explorer', 'the explorer server\'s own pages name themselves too: ' + doc.title);

// ---- clicks, the search box, and a link meant for another tab
await go('#explorer/blocks'); p.click($('#ex-list td')); check(hash === '#explorer/block/60', 'a click on a row opens its block');
await settle(); p.type($('#ex-q'), '1,2'); p.submit($('[data-form="ex-find"]')); check(hash === '#explorer/block/12', 'the search box finds');
await go('#explorer/blocks'); (doc.on.click || []).forEach((fn) => fn({ target: $('#ex-list a'), ctrlKey: true, preventDefault() { bad++; console.error('FAIL a Ctrl+click is the browser\'s'); } }));
check(hash === '#explorer/blocks', 'Ctrl+click stays here');

// ---- the chain moves; the node goes away and comes back; an old node
mine(++node.height); await go('#'); t = await status(); check(t.includes('Block 61'), 'the overview follows the chain');
node.down = true; t = await go('#explorer/block/30'); check(t.includes('The block could not be read. the node did not answer'), 'a node that is down is said so: ' + t.slice(0, 300));
await status(); await go('#explorer/address/' + g1(2)); check(seen().includes('The address could not be read.'), 'for an address too');
t = await go('#explorer'); check(t.includes('The node does not answer just now.') && t.includes('The blocks could not be read.'), 'and on the overview');
await go('#explorer/block/30'); node.down = false; t = await status(); check(t.includes(node.blocks.get(30).id), 'once it answers, the page fills in by itself');
// a node before 1.0.6 has no history, and a browser hides its 404, which has no CORS header (or shows it, behind a host that
// adds one). A newer node's refusal is readable, and a slow answer is no refusal
const says = async (how) => { node.history = how; await go('#explorer'); const s = await go('#explorer/address/' + g1(3)); node.history = null; return s; }, OLD = 'This history needs a newer server.';
for (const [how, what] of [[() => { throw new TypeError('Failed to fetch'); }, 'hidden'], [() => null, 'readable']]) { t = await says(how); check(t.includes(OLD) && t.includes('12.50 GOOSE'), `a node before 1.0.6, its 404 ${what}: ` + t.slice(-300)); }
for (const [how, what] of [[() => new Response('{"ok":false,"error":"busy"}', { status: 503 }), 'the node refused: busy'], [() => { throw new DOMException('timed out', 'TimeoutError'); }, 'the node did not answer']]) {
  t = await says(how); check(!t.includes(OLD) && t.includes('The address could not be read. ' + what), 'a newer node that is ' + what + ': ' + t.slice(-300));
}

// ---- "Ask for proof" with a real signature
await go('#explorer/address/' + me.address);
const send = (s) => $(s).on.submit.forEach((fn) => fn({ preventDefault() {} }));
$('#pf-me').value = 'alice'; $('#pf-them').value = 'bob'; $('#pf-deal').value = 'a hat'; $('#pf-hold').value = '60'; send('#pf-ask');
renameSync(join(tmp, 'message.js'), join(out, 'message.js'));
$('#pf-proof').value = W.signMessage(me, $('#pf-line').textContent); send('#pf-made');
for (let i = 0; i < 100 && !/signed|Not good/.test($('#pf-out').textContent); i++) await new Promise((r) => setTimeout(r, 20));
check($('#pf-out').textContent === 'This address signed your line.', 'a good proof: ' + $('#pf-out').textContent);
$('#pf-proof').value = $('#pf-proof').value.replace('a hat', 'a cat'); send('#pf-made'); await new Promise((r) => setTimeout(r, 200));
check($('#pf-out').textContent.startsWith('Not good: the signature does not match'), 'a changed one');

// ---- over all of it: no wallet's words, and nobody else asked
const theirs = /They sign it in their wallet: Settings, "Sign a message"/g;
const wallet = words.map((w) => /.{0,40}(your wallet|this wallet|light mode|\bSettings\b).{0,40}/i.exec(w.replace(theirs, ''))).filter(Boolean);
check(wallet.length === 0, 'no words of a wallet: ' + wallet.map((m) => m[0]));
check(node.asked.length > 50 && node.asked.every((u) => u.startsWith(NODE + '/api/') || u.startsWith(SERVER + '/api/explorer/')), 'only the two servers are asked');

const on = ['message.js', ...made.filter((f) => f.startsWith('vendor/@noble/post-quantum') && f.endsWith('.js'))];
console.log(`website's explorer page: ${ok} ok, ${bad} failed (gzip: first view ${kb([...first])} KB in ${first.size} files, an address page's QR code ${kb(['qr.js'])} KB, checking a proof ${kb(on)} KB)`);
process.exit(bad ? 1 : 0);
