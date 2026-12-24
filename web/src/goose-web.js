// The web wallet's window.goose (node/crates/goose-wallet-app/UI-CONTRACT.md): the desktop wallet's screens, with this
// file in place of the app. Keys are made, kept and used only in this page: the browser keeps the sealed key file
// (localStorage), the key itself only in memory while the wallet is open. Nothing secret is ever sent anywhere: the
// node gets signed sends and questions about public accounts, nothing else.
//
// What the desktop does on the PC (mining, science, its own node, updates, bug reports, quitting) is not here: those
// commands answer with code "web" and their screens are hidden (web.css). The Explorer, Pool and Leaderboard tabs
// read the same node (the goose pool's) through reads.js, which checks blocks and cleans the pool's words.
import * as W from './wallet-core.js';
import * as R from './reads.js';
import NET from './net.js';

const COIN = 100000000;
const LOCK_MINUTES = 15;
const ON_ITS_WAY_MAX = 16, RESEND_MS = 60000, GIVE_UP_MS = 10 * 60000, KEEP_ITEMS = 200, HISTORY_BLOCKS = 30, NONCE_BELIEVABLE = 2 ** 48;
const FETCH_MS = 15000;
// the longest answers read: a node's (a whole block in hex is at most about 1 MiB) and the pool's pages (the desktop's cap)
const NODE_MAX = 2 << 20, POOL_MAX = 1 << 20;
const FEE_HIGH_TIMES = 100n;
const MIN_FEE = BigInt(NET.minFee);   // pinned by the build, as the desktop's own rules: never a node's word
const LINKS = {
  kessler_team: 'https://kesslerathome.org/team_display.php?teamid=79',
  source: 'https://github.com/plzgib/goosecoin',
  explorer: 'https://www.plzgib.info/goosecoin/explorer/',
};
const PASSPHRASE_WARNING = 'With a passphrase, the 24 words restore this wallet only together with the same ' +
  'passphrase. Nobody can recover a forgotten passphrase: forgetting it means losing access for good.';
const OWN_ADDRESS = "that is this wallet's own address: you cannot send GOOSE to yourself";
const WHY = {
  E_TX_FUNDS: 'not enough GOOSE for the amount and the fee',
  E_TX_AMOUNT: 'the amount must be more than zero',
  E_TX_FEE: 'the fee is below the smallest fee',
  E_TX_ADDR: 'the chain does not take a send to this address',
  E_TX_NONCE: 'its number does not fit: another send used it, or an earlier one has not landed',
  E_TX_KEY: 'the node did not accept its signature',
  E_TX_SIG: 'the node did not accept its signature',
};
const DESKTOP = 'This runs in the desktop wallet. The web wallet holds and sends GOOSE only.';
const NO_MEMORY = 'this device did not give the browser the 64 MiB of memory the key file needs: close other tabs and apps, then try again';
// the wallet never runs inside another page (a frame could cover its buttons with others)
if (window.top !== window.self) throw new Error('the web wallet does not run inside another page');
const chainId = W.unhex(NET.chainId, 32);
const net = { netId: NET.net, chainId };

// ------------------------------------------------------------------ storage: the sealed key file, contacts, sends
const KEY = (k) => `goose-web/${NET.net}/${k}`;
const store = {
  get: (k) => localStorage.getItem(KEY(k)),
  set: (k, v) => localStorage.setItem(KEY(k), v),
  // a kept list; one that does not read as a list counts as empty
  list: (k) => { try { const v = JSON.parse(store.get(k)); return Array.isArray(v) ? v : []; } catch { return []; } },
};
const keyfile = () => store.get('keyfile');
// asks the browser not to clear this site's storage when space runs short (some browsers clear it anyway after weeks
// without a visit: the 24 words and a key file copy are the way back)
const keep = () => { try { navigator.storage && navigator.storage.persist && navigator.storage.persist().catch(() => {}); } catch { /* no */ } };
const head = () => { const t = keyfile(); if (!t) return null; try { return W.readHead(t); } catch { return null; } };

// ------------------------------------------------------------------ errors in the contract's shape
const fail = (msg, code = null) => Object.assign(new Error(msg), { code });
const LOCKED = () => fail('the wallet is locked', 'locked');
const NONE = () => fail('there is no wallet yet', 'no_wallet');

// ------------------------------------------------------------------ Argon2id off the page's thread (kdf-worker.js)
function kdf(password, salt, m, t, p) {
  // both wallets write 64 MiB: more is never asked of a browser
  if (m > W.M_KIB) throw fail('this key file asks for more than 64 MiB of memory: open it in the desktop wallet');
  return new Promise((resolve, reject) => {
    const w = new Worker(new URL('./kdf-worker.js', import.meta.url), { type: 'module' });
    const pw = new TextEncoder().encode(password);
    w.onmessage = (e) => { w.terminate(); e.data.key ? resolve(e.data.key) : reject(fail(NO_MEMORY)); };
    w.onerror = () => { w.terminate(); reject(fail('the browser could not start the key worker')); };
    w.postMessage({ pw, salt, m, t, p }, [pw.buffer]);
  });
}
const open = (text, password) => W.openKeyfileWith(kdf, text, password);
// a new key file takes the old one's place only once it has opened again (as the desktop's seal_checked). The seal
// binds its salt and Argon2 settings, so opening it needs the very key that sealed it: that key is used, not made twice
async function sealChecked(keys, password) {
  let key;
  const once = async (...a) => (key ??= await kdf(...a)).slice();
  const text = await W.sealKeyfileWith(once, keys, NET.net, password);
  const back = (await W.openKeyfileWith(once, text, password)).keys;
  W.wipe(key);
  const same = back.address === keys.address && back.words.length === keys.words.length && back.words.every((b, i) => b === keys.words[i]);
  W.wipeKeys(back);
  if (!same) throw fail('the new key file did not open again: nothing changed');
  return text;
}

// ------------------------------------------------------------------ arguments
const str = (a, k) => { if (typeof a[k] !== 'string') throw fail(`${k} is missing`); return a[k]; };
function secret(a, k, what) {
  const v = a[k];
  if (v === undefined || v === null) return null;
  if (typeof v !== 'string') throw fail(`the ${what} is text`);
  if (!v) throw fail(`an empty ${what} is no ${what}: type one, or choose none`);
  return v;
}
function newPassword(a, k = 'password', what = 'password') {
  const pw = secret(a, k, what);
  if (pw === null) throw fail('the web wallet always needs a password: anyone who can open this browser could otherwise spend from it');
  if ([...pw].length < 10) {
    throw fail(`a ${what} needs at least 10 characters: a short one is easy to guess, and a copy of the key file can end up in a synced folder`);
  }
  return pw;
}

// ------------------------------------------------------------------ the node (one, NET.node: the goose pool's)
// The answer's bytes as text, read only up to `max` bytes (a longer answer is stopped there and reads as null).
async function capped(r, max) {
  if (Number(r.headers.get('content-length')) > max) { r.body?.cancel().catch(() => {}); return null; }
  if (!r.body) { const t = await r.text(); return t.length <= max ? t : null; }
  const reader = r.body.getReader(), parts = [];
  let n = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    n += value.length;
    if (n > max) { reader.cancel().catch(() => {}); return null; }
    parts.push(value);
  }
  return new TextDecoder().decode(W.concat(...parts));
}
async function ask(path, who, max = NODE_MAX) {
  let r;
  try { r = await fetch(NET.node + path, { cache: 'no-store', credentials: 'omit', referrerPolicy: 'no-referrer', signal: AbortSignal.timeout(FETCH_MS) }); }
  catch { throw fail(`${who} did not answer`); }
  let o = null;
  try { const t = await capped(r, max); if (t !== null) o = JSON.parse(t); } catch { /* not JSON, cut off or too long */ }
  return { status: r.status, o: o && typeof o === 'object' && !Array.isArray(o) ? o : null };
}
const word = (o) => String((o && o.error) || '?').replace(/[^A-Za-z0-9_]/g, '').slice(0, 32) || '?';
async function get(path) {
  const { status: st, o } = await ask(path, 'the node');
  if (st !== 200 || !o) throw fail(`the node refused: ${word(o)}`);
  return o;
}
// the same, but null when the node has no such thing (404 not_found)
async function getOrNone(path) {
  const { status: st, o } = await ask(path, 'the node');
  if (st === 404 && word(o).includes('not_found')) return null;
  if (st !== 200 || !o) throw fail(`the node refused: ${word(o)}`);
  return o;
}
// The page does not read the answer to POST /api/tx (a node from before 1.0.6 has no CORS on it): it is sent as a simple
// request, and where it went is asked afterwards (GET /api/tx). The send's id is known before it goes out.
async function postTx(txHex) {
  await fetch(NET.node + '/api/tx', {
    method: 'POST', mode: 'no-cors', credentials: 'omit', referrerPolicy: 'no-referrer', signal: AbortSignal.timeout(FETCH_MS),
    headers: { 'Content-Type': 'text/plain' }, body: JSON.stringify({ tx: txHex }),
  });
}
const dec = (v, what) => {
  if (typeof v !== 'string' || !/^\d{1,20}$/.test(v)) throw fail(`the node's answer has no number ${what}`);
  return W.u64(BigInt(v), what);
};
async function status() {
  const s = await get('/api/status');
  if (s.chain_id !== NET.chainId) throw fail("this node is on another chain: its CHAIN_ID is not this wallet's");
  const h = Number(dec(s.height, 'height'));
  if (!(h < NONCE_BELIEVABLE)) throw fail("the node's height is not believable");
  const opt = (v, what) => { try { return dec(v, what); } catch { return null; } };
  const time = opt(s.time, 'time');
  // the vault's drip length only splits the balance on screen (light mode trusts the pool for balances)
  return { height: h, time: time === null ? null : Number(time), ready: s.ready !== false, drip: opt(s.rules && s.rules.VAULT_DRIP_BLOCKS, 'drip') ?? 2880n };
}
async function account(addr) {
  const a = await get('/api/account?addr=' + W.hex(addr));
  return { raw: a, balance: dec(a.balance, 'balance'), nonce: dec(a.nonce, 'nonce') };
}
const show = (units) => W.showAmount(units, COIN);
const amount = (text) => { try { return W.parseAmount(String(text).trim(), COIN); } catch { throw fail(`${JSON.stringify(text)} is not an amount of GOOSE`); } };
// what the science vault still holds at tip h: each tranche less what its drip has paid (goose-wallet-app income.rs)
function vaultHeld(raw, h, drip) {
  let held = 0n;
  for (const x of (Array.isArray(raw.held) ? raw.held : []).slice(0, 10000)) {
    let gross, release;
    try { gross = dec(x.gross, 'gross'); } catch { continue; }
    try { release = dec(x.release, 'release'); } catch { release = 2n ** 64n - 1n; }
    const H = BigInt(h);
    let paid = 0n;
    if (H >= release) { let b = H - release + 1n; if (b > drip) b = drip; paid = gross * b / (drip > 0n ? drip : 1n); }
    held += gross - paid;
  }
  return held;
}
const vesting = (raw) => (Array.isArray(raw.vesting) ? raw.vesting : []).slice(0, 10000)
  .reduce((s, x) => { try { return s + dec(x.left, 'left'); } catch { return s; } }, 0n);

// ------------------------------------------------------------------ the open wallet, the idle lock, events
let keys = null, file = null, lastUse = Date.now(), busy = 0;   // file: the key file `keys` came from; busy: when a send started (0: none)
const listeners = {};
const emit = (ev, data) => (listeners[ev] || []).forEach((fn) => { try { fn(data); } catch (e) { console.error(e); } });
const opened = (k, text = keyfile()) => { if (keys) W.wipeKeys(keys); keys = k; file = text; lastUse = Date.now(); balSeen = ''; past = { blocks: new Map() }; tick(); };
// `why` when the wallet locked by itself: the screens are told
function lock(why) { if (!keys) return; W.wipeKeys(keys); keys = null; if (why) emit('locked', { why }); }
// the open wallet's key, only while the key file it came from is still this browser's: another tab may have put one in its place
const need = () => { if (keys && keyfile() !== file) lock('elsewhere'); if (!keys) throw (keyfile() ? LOCKED() : NONE()); return keys; };
// after every wait: the wallet may have been locked (and its key wiped) meanwhile
const still = (k) => { if (need() !== k) throw LOCKED(); return k; };
// the idle lock: by the timer, and before any use counts, so that the first touch on a device that slept through the
// timer locks the wallet and does not renew it. A clock set back does not make the wallet's last use later than now
const idle = () => { lastUse = Math.min(lastUse, Date.now()); if (!(busy && Date.now() - busy < 120000) && Date.now() - lastUse > LOCK_MINUTES * 60000) lock('idle'); };
const used = () => { idle(); lastUse = Date.now(); };
['pointerdown', 'keydown', 'wheel', 'touchstart'].forEach((ev) => addEventListener(ev, used, { passive: true, capture: true }));
setInterval(idle, 10000);
// leaving the page drops the key at once, also when the browser keeps the page for the Back button
addEventListener('pagehide', () => lock('left'));
// another tab locked the wallet, changed the key file or cleared everything (a null key): this tab locks too
addEventListener('storage', (ev) => { if ([KEY('keyfile'), KEY('lock'), null].includes(ev.key)) lock('elsewhere'); });

// ------------------------------------------------------------------ sends of this wallet (kept in this browser)
// Every read-change-write of the list, and every send, runs under one lock that this wallet's tabs share (Web
// Locks), so neither a tick nor a second tab writes over a send, and two tabs never sign the same number. A browser
// without Web Locks leaves the list as it is and sends nothing.
const sends = () => store.list('sends').filter((x) => x && /^[0-9a-f]{64}$/.test(x.id) && typeof x.status === 'string'
  && /^\d{1,20}$/.test(x.nonce) && /^\d{1,20}$/.test(x.amount) && /^\d{1,20}$/.test(x.fee));
// the newest KEEP_ITEMS lines, and every send still on its way, or refused with a question to ask (`ask`), however old
function saveSends(list) {
  let extra = list.length - KEEP_ITEMS;
  store.set('sends', JSON.stringify(list.filter((x) => !(extra > 0 && x.status !== 'on its way'
    && !(x.ask && x.status.startsWith('refused')) && extra--))));
}
// Wallet k's sends that a node may not have in its balance and number yet: on their way, or landed less than 2,880 blocks
// down (a node that fell back behind such a block still gives the number the send used, and the balance from before it).
// Another wallet's do not count: this browser may have had one before. Lines from before `from` was kept do not say whose
// they are: of those, only the ones on their way count.
const openSends = (k, list) => list.filter((x) => (x.from ? x.from === k.address && !x.status.startsWith('refused') : x.status === 'on its way')
  && (x.height == null || tipSeen - x.height < 2880));
// What open sends still take from a balance. `nonce` is the account's, read with that balance: a send with a lower number is
// paid for in it already. A line without `from` counts only when its signed bytes (a type byte, then the sender) are k's.
const unpaid = (k, open, nonce) => open.reduce((sum, x) => (BigInt(x.nonce) >= nonce
  && (x.from || String(x.raw).slice(2, 66) === W.hex(k.addr)) ? sum + BigInt(x.amount) + BigInt(x.fee) : sum), 0n);
// The number of the next send: the lowest one, from the account's own on, that no open send holds. So a refused send's
// number is the first to be used again, and of two sends with one number only one can land.
const nextNonce = (open, nonce) => { while (open.some((x) => BigInt(x.nonce) === nonce)) nonce++; return nonce; };
// whose a line is: lines from before `from` was kept do not say, and count as k's
const own = (k, x) => !x.from || x.from === k.address;
// true when another send of x's wallet with x's number is in a block: while it is, x can never land
const numberLanded = (list, x) => list.some((y) => y.from === x.from && y.nonce === x.nonce && y.status.startsWith('in block'));
// A send of k's to `to` was refused, and a new one with the number `next` could be mined beside it, as their numbers differ:
// the node's word is all there is for the refusal. `ask`: no send to `to` was made past its number since.
const refusedMayLand = (k, list, next, to) => list.some((x) => own(k, x) && x.ask && x.other === to && x.status.startsWith('refused')
  && BigInt(x.nonce) !== next);
const MAYBE_PAID = 'The node refused an earlier send, but it may have arrived after all, or may still arrive. '
  + 'Check with the person you paid, or on another node, before you send again.';
const exclusive = (fn) => (navigator.locks ? navigator.locks.request(`goose-web/${NET.net}/sends`, fn)
  : Promise.reject(fail('this browser cannot keep two tabs of the wallet from sending at the same moment, so it sends nothing: open the wallet in an up-to-date browser, over https')));
let tipSeen = null, balSeen = '', ticking = false;
async function tick() {
  if (ticking) return;
  ticking = true;
  try {
    let st;
    try { st = await status(); } catch { return; }
    if (tipSeen !== st.height) { tipSeen = st.height; emit('block', { height: st.height, time: st.time }); }
    if (!keys) return;
    const k = keys;
    try {
      const b = await balanceOf(k, st);
      const sig = JSON.stringify(b);
      if (keys === k && sig !== balSeen) { balSeen = sig; emit('balance', b); }
    } catch { /* the next tick */ }
    if (navigator.locks) await exclusive(() => track(k, st));
  } catch (e) {
    console.error(e);
  } finally {
    ticking = false;
  }
}
const refuse = (x, code, st) => {
  x.status = `refused (${code})`; x.height = null; x.refusedAt = st.height; x.ask = true; delete x.raw;
  emit('refused', { id: x.id, code });
};
// whether the node has a send, waiting or in a block
const shows = (id) => get('/api/tx?id=' + id).then((o) => ['waiting', 'mined'].includes(o.status), () => false);
// Where each send is, by its id (GET /api/tx). Asked at every look: a send on its way, one in the newest 10 blocks, and one
// refused less than 120 blocks ago. Asked every half hour: a send in a block until a look finds it 2,880 blocks down, where no
// reorganisation takes it back (its bytes go then, so `raw` says that look is still to come), and a refused one always, in
// case it is in a block after all.
async function track(k, st) {
  const list = sends(), now = Date.now();
  for (const x of list) {
    if (x.height > st.height) continue;   // a node that has not reached a send's block cannot take it back
    const deep = x.height == null ? 0 : st.height - x.height;
    const due = x.status === 'on its way' || (x.status.startsWith('in block') && deep < 10) || st.height - x.refusedAt < 120
      || ((deep < 2880 || x.raw) && now - (x.checked || 0) > 1800000);
    if (!due) continue;
    let o;
    try { o = await get('/api/tx?id=' + x.id); } catch { continue; }
    x.checked = now;
    if (o.status === 'mined') {
      let h;
      try { h = Number(dec(o.height, 'height')); } catch { continue; }
      if (h > st.height) continue;   // no block above the node's own tip is believed
      if (x.status !== `in block ${h}`) { x.status = `in block ${h}`; x.height = h; if (own(k, x)) emit('landed', { id: x.id, height: h }); }
      if (st.height - h >= 2880) delete x.raw;
      continue;
    }
    if (o.status === 'waiting') {
      x.shown = now;
      if (x.status !== 'on its way') { x.status = 'on its way'; x.height = null; }
      continue;
    }
    if (x.status.startsWith('refused')) continue;   // still in no block
    if (x.status !== 'on its way') { x.status = 'on its way'; x.height = null; x.shown = now; }   // its block left the best chain
    if (!own(k, x)) continue;   // another wallet's: left as it is until that wallet is open
    if (numberLanded(list, x)) refuse(x, 'nonce_used_elsewhere', st);
    else if (x.raw && now - (x.offered || 0) > RESEND_MS) {
      x.offered = now;
      postTx(x.raw).catch(() => {});
    } else if (st.ready && now - (x.shown || x.time * 1000) > GIVE_UP_MS) {
      // offered under a minute ago (after a closed page too), and for ten minutes a node that is up to date has not shown it
      refuse(x, 'not_taken', st);
    }
  }
  saveSends(list);
}
setInterval(tick, 15000);

async function balanceOf(k, st) {
  const open = openSends(k, sends());   // before the node is asked: one that lands meanwhile is in the one or the other
  const a = await account(k.addr);
  const owed = unpaid(k, open, a.nonce);
  return {
    balance_base: a.balance.toString(), balance_goose: show(a.balance), spendable_goose: show(a.balance > owed ? a.balance - owed : 0n),
    held_goose: show(vaultHeld(a.raw, st.height, st.drip)), dripping_goose: show(vesting(a.raw)),
    nonce: a.nonce.toString(), height: st.height, source: 'reported by the pool',
  };
}

// ------------------------------------------------------------------ addresses
function checkAddress(to) {
  to = String(to).trim();
  if (!to.toLowerCase().startsWith('goose1')) throw fail('a GOOSE address starts with goose1');
  const x = W.decodeAddress(to);
  if (!x) throw fail(to.startsWith('goose1') ? 'this address has a typo: check it letter by letter' : 'a GOOSE address starts with goose1');
  let reserved = null;
  if (W.addrClass(x) === 'reserved') {
    if (x[31] === 0) reserved = 'burn';
    else if (x[31] === 1) reserved = 'pool';
    else throw fail('this is a reserved address that the chain does not take');
  }
  const warning = reserved === 'burn' ? 'This is the burn address: GOOSE sent there is gone for good.'
    : reserved === 'pool' ? "This is the goose pool's own account: GOOSE sent there is paid out to the pool's members, not to a person you name." : null;
  return { bytes: x, address: W.encodeAddress(x), own: !!keys && W.hex(keys.addr) === W.hex(x), reserved, reserved_warning: warning };
}

// ------------------------------------------------------------------ contacts (not secret: names and addresses)
const contacts = () => store.list('contacts').filter((c) => c && typeof c.name === 'string' && typeof c.address === 'string');
function contactsSave(a) {
  const name = str(a, 'name').trim().replace(/\s+/g, ' ');
  if ([...name].length < 1 || [...name].length > 40 || /\p{Cc}/u.test(name)) throw fail('a name is 1 to 40 letters, with no control characters');
  const address = checkAddress(str(a, 'address')).address;
  const list = contacts(), was = typeof a.was === 'string' ? a.was : null;
  const at = was === null ? -1 : list.findIndex((c) => c.address === was);
  if (was !== null && at < 0) throw fail('that entry is not in the address book');
  if (list.some((c, i) => c.address === address && i !== at)) throw fail('this address is in the address book already');
  if (at < 0 && list.length >= 500) throw fail('the address book holds 500 entries at most');
  if (at < 0) list.push({ name, address }); else list[at] = { name, address };
  store.set('contacts', JSON.stringify(list));
  return { contacts: list };
}

// ------------------------------------------------------------------ the explorer (read only, explorer.rs)
const explorer = R.explorer({ net: NET.net, chainId: NET.chainId, genesisTime: Number(NET.genesisTime) || 0, get, getOrNone,
  tip: async () => (await status()).height, show });

// ------------------------------------------------------------------ the goose pool's numbers (read only)
// The pool's read-only pages, on the same node: numbers, addresses and short cleaned names only reach a screen. (A node from
// before 1.0.6 has no CORS on a refusal (busy, no such page): it reads "did not answer".)
async function poolPage(path) {
  const { status: st, o } = await ask(path, 'the goose pool', POOL_MAX);
  if (st === 200 && o) return o;
  if (st === 404) return null;
  throw fail("the goose pool's answer does not read");
}
const mineAddr = () => (keys ? keys.address : null);

// ------------------------------------------------------------------ signed messages (goose-wallet message.rs)
// Signed in this page with the open wallet's key; nothing is sent anywhere and nothing costs GOOSE.
function messageSign(a) {
  const k = need(), text = str(a, 'text');
  try { return { address: k.address, message: text, proof: W.signMessage(k, text) }; } catch (e) { throw fail(e.message); }
}
function messageVerify(a) {
  const proof = str(a, 'proof');
  if (new TextEncoder().encode(proof).length > 64 * 1024) throw fail('this is too long to be a signed message');
  let v;
  try { v = W.verifyMessage(proof); } catch (e) { throw fail(e.message); }
  return { address: v.address, message: v.message, mine: !!keys && W.hex(keys.addr) === W.hex(v.addr) };
}

// ------------------------------------------------------------------ the commands
async function quote(a) {
  const k = need();
  const c = checkAddress(str(a, 'to'));
  if (c.own) throw fail(OWN_ADDRESS);
  const amt = amount(str(a, 'amount'));
  const fee = a.fee === undefined || a.fee === null || a.fee === '' ? MIN_FEE
    : typeof a.fee === 'string' ? amount(a.fee) : (() => { throw fail('fee is text, like "0.01"'); })();
  const total = amt + fee;
  if (total > 2n ** 64n - 1n) throw fail('too large');
  const list = sends(), open = openSends(k, list);
  await status();   // the node is on this wallet's chain
  // enough or not is the rules' own sum, made here on the balance the node reports, less what open sends still take
  // (a node's own quote looks at the balance alone)
  const acc = await account(k.addr);
  const code = amt < 1n ? 'E_TX_AMOUNT' : fee < MIN_FEE ? 'E_TX_FEE' : unpaid(k, open, acc.nonce) + total > acc.balance ? 'E_TX_FUNDS' : null;
  return {
    view: {
      to: c.address, amount_goose: show(amt), fee_goose: show(fee), total_goose: show(total), enough: !code, why: code && WHY[code],
      fee_high: fee > MIN_FEE * FEE_HIGH_TIMES, reserved: c.reserved, reserved_warning: c.reserved_warning,
      maybe_paid: refusedMayLand(k, list, nextNonce(open, acc.nonce), c.address) ? MAYBE_PAID : null,
    },
    to: c.bytes, amt, fee, total,
  };
}

async function send(a) {
  if (busy) throw fail('a send is being made: wait a moment');
  busy = Date.now();
  try {
    const k = need();
    const { view, to, amt, fee, total } = await quote(a);
    if (!view.enough) throw fail(view.why || 'this send would be refused');
    if (view.fee_high && a.fee_high_ok !== true) throw fail('the fee is over 100 times the smallest fee: confirm it to send');
    if (view.reserved && a.reserved_ok !== true) throw fail(`${view.reserved_warning} Confirm it to send.`);
    return await exclusive(async () => {
      const acc = await account(still(k).addr);
      if (acc.nonce > BigInt(NONCE_BELIEVABLE)) throw fail("the node's answer for this wallet is not believable: send nothing through it");
      const list = sends();
      const mine = openSends(k, list).filter((x) => BigInt(x.nonce) >= acc.nonce);
      // again, now that no other tab can send: one may have since the quote
      const owed = unpaid(k, mine, acc.nonce);
      if (owed + total > acc.balance) throw fail(WHY.E_TX_FUNDS);
      // the node's yes or no to a send is not read here (postTx): a send goes out only behind sends the node shows now,
      // never behind one it may have refused or lost
      for (const x of mine) if (x.status.startsWith('in block')) x.checked = 0;   // its block may have left the chain: the next look asks
      if ((await Promise.all(mine.filter((x) => x.status === 'on its way').map((x) => shows(x.id)))).includes(false)) {
        throw fail('an earlier send has not shown up at the node yet: wait until it does (at most 10 minutes), then send this one');
      }
      if (mine.length >= ON_ITS_WAY_MAX) throw fail(`${ON_ITS_WAY_MAX} sends are on their way: wait for one to land`);
      const nonce = nextNonce(mine, acc.nonce);
      if (refusedMayLand(k, list, nonce, view.to) && a.again_ok !== true) throw fail(`${MAYBE_PAID} Go back to confirm it.`);
      for (const x of list) if (own(k, x) && x.other === view.to && BigInt(x.nonce) < nonce) delete x.ask;
      const { txid, tx } = W.buildSend(net, still(k), to, amt, fee, nonce);
      // written down BEFORE it goes out, so a lost answer never leads to the same GOOSE sent twice
      const item = { id: txid, from: k.address, raw: tx, nonce: nonce.toString(), amount: amt.toString(), fee: fee.toString(), other: view.to,
        time: Math.floor(Date.now() / 1000), status: 'on its way', height: null, offered: Date.now() };
      // a refused send made again with the same number has the same id: it takes the old line's place
      const all = [...list.filter((x) => x.id !== txid), item];
      saveSends(all);
      try { await postTx(tx); } catch { /* asked below */ }
      let shown;
      for (const ms of [800, 1600, 3200]) {
        await new Promise((r) => setTimeout(r, ms));
        if (shown = await shows(txid)) break;
      }
      const warnings = shown ? [] : ['The node has not shown this send yet. It is saved and offered again every minute for ten '
        + 'minutes; do not send it again. If the node never shows it, it is marked refused and the GOOSE stays in your wallet.'];
      return { ...view, id: txid, status: 'on its way', warnings };
    });
  } finally {
    busy = 0;
  }
}

// What reached or left this wallet's address in a block: the node names the blocks (GET /api/history), and each is read
// and checked as the Explorer's are. Kept in memory while the wallet is open; the newest 10 blocks of the chain are read
// again at each look, as a reorganisation can change them. A block's sends are kept last first. `since` is the tip at the
// first list: what is at or under it was in the chain before this wallet looked, and is `old`, never news, however late
// it is read.
let past;   // of the open wallet: blocks (a block's height to the sends in it) and since
async function history(k) {
  const p = past, o = await get('/api/history?addr=' + W.hex(k.addr));   // a node from before 1.0.6 has no such page
  const tip = Number(dec(o.height, 'height'));
  const heights = (Array.isArray(o.heights) ? o.heights : []).slice(0, HISTORY_BLOCKS).map((h) => Number(dec(h, 'height')));
  p.since ??= tip;
  for (const h of p.blocks.keys()) if (!heights.includes(h)) p.blocks.delete(h);
  await Promise.all(heights.filter((h) => !p.blocks.has(h) || tip - h < 10).map(async (h) => {
    try {
      const b = await explorer.block({ height: h });
      p.blocks.set(h, b.txs.filter((t) => t.from === k.address || t.to === k.address).map((t) => ({ ...t, time: b.time })).reverse());
    } catch { /* the next look */ }
  }));
}

// What the blocks show: what arrived, and this wallet's sends, also those made elsewhere with the same key. Then this
// browser's own list of sends (another wallet's, from before, are not this one's lines) for those no block read here holds:
// a block's word, and its time, go before the list's.
async function activity() {
  const k = need();
  await history(k).catch(() => {});   // no answer: the blocks read before
  still(k);
  const read = [...past.blocks.values()].flat(), ids = new Set(read.map((t) => t.id));
  const made = sends().filter((x) => own(k, x) && !ids.has(x.id)).reverse().map((x) => ({
    kind: 'sent', amount_goose: show(BigInt(x.amount)), fee_goose: show(BigInt(x.fee)), other: x.other, id: x.id,
    height: x.height ?? null, time: x.time, status: x.status,
  }));
  const rest = read.map((t) => ({
    ...(t.from === k.address ? { kind: 'sent', fee_goose: t.fee_goose, other: t.to } : { kind: 'received', other: t.from }),
    amount_goose: t.amount_goose, id: t.id, height: t.height, time: t.time, status: `in block ${t.height}`, old: t.height <= past.since,
  }));
  return { items: [...made, ...rest].sort((a, b) => b.time - a.time) };
}

async function create(a, wordsBytes) {
  if (keyfile()) throw fail('this browser has a wallet already');
  const pw = newPassword(a);
  const pp = secret(a, 'passphrase', 'passphrase');
  if (pp !== null) { try { W.passphraseOk(pp); } catch (e) { throw fail(e.message); } }
  const fresh = !wordsBytes;
  const w = wordsBytes || W.random(32);
  const k = W.keysFromWords(w, pp);
  W.wipe(w);
  try {
    const text = await sealChecked(k, pw);
    if (keyfile()) throw fail('this browser has a wallet already');
    store.set('keyfile', text);
  } catch (e) { W.wipeKeys(k); throw e; }
  keep();
  const v = { address: k.address, warnings: k.passphrase ? [PASSPHRASE_WARNING] : [] };
  if (fresh) v.words = W.toWords(k.words);
  opened(k);
  return v;
}

const words = (a) => { try { return W.fromWords(str(a, 'words')); } catch (e) { throw fail(e.message); } };

async function recover(a) {
  if (keys) throw fail('the wallet is open: change its password in Settings');
  const h0 = keyfile();
  if (!h0) throw NONE();
  const h = W.readHead(h0);
  const w = words(a);
  const pw = newPassword(a);
  const pp = secret(a, 'passphrase', 'passphrase');
  if (pp === null && h.passphrase) throw fail('this wallet has a passphrase: type it with the words');
  if (pp !== null && !h.passphrase) throw fail('this wallet has no passphrase: leave it empty');
  const k = W.keysFromWords(w, pp);
  W.wipe(w);
  if (k.address !== h.addr) {
    W.wipeKeys(k);
    throw fail(h.passphrase ? 'these words and this passphrase open a different wallet, not the one in this browser: nothing changed'
      : 'these words open a different wallet, not the one in this browser: nothing changed');
  }
  try {
    const text = await sealChecked(k, pw);
    if (keyfile() !== h0) throw fail('the key file changed meanwhile: nothing changed');
    store.set('keyfile', text);
  } catch (e) { W.wipeKeys(k); throw e; }
  opened(k);
  return { address: k.address, warnings: [] };
}

async function importCopy(a) {
  if (keyfile()) throw fail('this browser has a wallet already');
  const text = str(a, 'text');
  if (text.length > 64 * 1024) throw fail('this is not a key file: it is far too big');
  let h;
  try { h = W.readHead(text); } catch (e) { throw fail(e.message); }
  if (!h.protected) throw fail('this copy has no password, so it is not kept: bring the wallet back with its 24 words');
  const pw = secret(a, 'password', 'password');
  if (pw === null) throw fail("type the copy's password");
  if (h.net !== NET.net) throw fail(`this key file is for ${h.net}, and this wallet runs ${NET.net}`);
  let k;
  try { k = (await open(text, pw)).keys; } catch (e) { throw fail(e.message); }
  try {
    const clean = await sealChecked(k, pw);
    if (keyfile()) throw fail('this browser has a wallet already');
    store.set('keyfile', clean);
  } catch (e) { W.wipeKeys(k); throw e; }
  keep();
  opened(k);
  return { address: k.address, warnings: k.passphrase ? [PASSPHRASE_WARNING] : [] };
}

async function changePassword(a) {
  const k = need(), text = keyfile();
  const cur = secret(a, 'password', 'password');
  if (cur === null) throw fail("type the wallet's current password");
  const pw = newPassword(a, 'new_password', 'new password');
  let back;
  try { back = (await open(text, cur)).keys; } catch (e) { throw fail(e.message); }
  if (back.address !== k.address) { W.wipeKeys(back); throw fail('the key file in this browser is not the open wallet\'s: nothing changed'); }
  let sealed;
  try { sealed = await sealChecked(back, pw); } finally { W.wipeKeys(back); }
  still(k);
  store.set('keyfile', file = sealed);
  return { protected: true };
}

// a copy of the sealed key file, byte for byte, as a download (the desktop puts it in Documents)
function backup() {
  const k = need(), text = keyfile();
  if (W.readHead(text).addr !== k.address) throw fail('the key file in this browser is not the open wallet\'s: no copy was made');
  const tag = k.address.slice(6).replace(/[^a-z0-9]/g, '').slice(0, 8);
  const name = `goose3-key-copy-${tag}.key`;
  const url = URL.createObjectURL(new Blob([text], { type: 'application/octet-stream' }));
  const el = Object.assign(document.createElement('a'), { href: url, download: name, rel: 'noopener' });
  document.body.appendChild(el);
  el.click();
  el.remove();
  setTimeout(() => URL.revokeObjectURL(url), 30000);
  return { path: `your browser's downloads, as ${name}` };
}

const desktop = () => { throw fail(DESKTOP, 'web'); };
const COMMANDS = {
  'app.info': () => {
    const h = head();
    return {
      edition: 'mini', version: NET.version, net: NET.net, wallet: keys ? 'open' : h ? 'locked' : 'none',
      protected: !!h && h.protected, passphrase: !!h && h.passphrase, address: h ? h.addr : null, links: LINKS,
    };
  },
  'app.open_link': (a) => { if (!Object.values(LINKS).includes(a.url)) throw fail('the wallet opens only its own links'); window.open(a.url, '_blank', 'noopener,noreferrer'); return {}; },
  'app.touch': () => { used(); return {}; },
  'app.quit': () => { lock(); return {}; },
  'wallet.create': (a) => create(a, null),
  'wallet.restore': async (a) => { const v = await create(a, words(a)); delete v.words; return v; },
  'wallet.unlock': async (a) => {
    const text = keyfile();
    if (!text) throw NONE();
    const pw = secret(a, 'password', 'password');
    let k;
    try { k = (await open(text, pw)).keys; } catch (e) { throw fail(e.message); }
    opened(k, text);
    return { address: k.address };
  },
  // the other tabs hear it and lock too; with the storage full they do not, and this one is locked all the same
  'wallet.lock': () => { lock(); try { store.set('lock', String(Date.now())); } catch { /* full */ } return {}; },
  'wallet.words': async (a) => {
    const k = need();
    const pw = secret(a, 'password', 'password');
    if (pw === null) throw fail("type the wallet's password to see the words");
    const text = keyfile();
    if (!text || W.readHead(text).addr !== k.address) throw fail("the key file in this browser is not the open wallet's");
    try { W.wipeKeys((await open(text, pw)).keys); } catch (e) { throw fail(e.message); }
    still(k);
    return { words: W.toWords(k.words), passphrase: k.passphrase, warnings: k.passphrase ? [PASSPHRASE_WARNING] : [] };
  },
  'wallet.backup': backup,
  'wallet.import': importCopy,
  'wallet.recover': recover,
  'wallet.password': changePassword,
  'wallet.balance': async () => { const k = need(); return balanceOf(k, await status()); },
  'wallet.check_address': (a) => { const { bytes, ...v } = checkAddress(str(a, 'to')); return v; },
  'wallet.quote': async (a) => (await quote(a)).view,
  'wallet.send': send,
  'wallet.activity': activity,
  'contacts.list': () => ({ contacts: contacts() }),
  'contacts.save': contactsSave,
  'contacts.delete': (a) => { const ad = str(a, 'address'); const list = contacts().filter((c) => c.address !== ad); store.set('contacts', JSON.stringify(list)); return { contacts: list }; },
  'message.sign': messageSign,
  'message.verify': messageVerify,
  'chain.blocks': explorer.blocks,
  'chain.block': explorer.block,
  'chain.tx': explorer.tx,
  'pool.stats': async () => {
    const o = await poolPage('/pool/stats');
    if (!o) throw fail('this goose pool does not serve its numbers');
    return R.poolStats(o, mineAddr());
  },
  'pool.team': async () => { const o = await poolPage('/pool/team'); return o && o.ready === true ? R.poolTeam(o) : { ready: false }; },
  'pool.science': async () => {
    const o = await poolPage('/pool/science');
    if (!o) return { ready: false, missing: true };   // an older pool without the call
    return o.ready === true ? R.poolScience(o) : { ready: false };
  },
  'chain.status': async () => {
    const st = await status();
    return { height: st.height, synced: st.ready, peers: null, source: NET.node, block_seconds: 30, tip_time: st.time };
  },
  // what the desktop does on the PC: steady answers for the screens' status reads, words for anything else
  'mining.status': () => ({ on: false, threads: 1, max_threads: 1, hashrate: 0, mode: 'pool', pool: null, shares: 0, blocks: 0, state: 'stopped' }),
  'settings.get': () => ({
    threads: 1, max_threads: 1, proxy: '', pool_url: NET.node, start_mining: false, mining_toasts: false, idle_lock: true,
    idle_lock_minutes: LOCK_MINUTES, keep_in_tray: false, own_node: false, schedule_on: false, schedule: [], schedule_now: null, schedule_next: null,
    language: store.get('language') || 'en',
  }),
  // the screens' language (issue #115) is the one setting the web page keeps: in this browser, like the contacts
  'settings.set': (a) => {
    const keys = Object.keys(a || {});
    if (keys.length !== 1 || keys[0] !== 'language') return desktop();
    const l = String(a.language);
    if (!/^[a-z]{2,3}(-[A-Za-z]{2,4})?$/.test(l)) throw fail('language is a code like en or zh-CN');
    store.set('language', l);
    return COMMANDS['settings.get']();
  },
  'science.status': () => ({
    gpu: 'off', paused_until: null, pause_on_battery: true, temp_limit_c: 80, gpu_pct: 100, gpu_pct_live: false, on_battery: null,
    temp_c: null, boinc: DESKTOP, stop_unsure: false, running: false, progress: null, link: 'none', linked: false, user: null,
    code: null, link_note: '', allow_move_to: null, team: 79, note: '', client: 'none', account: 'none', account_name: null,
    team_state: 'unknown', setup_note: '',
  }),
  'update.check': () => ({ version: NET.version, state: 'off', latest: null, ready_at: null, note: 'The web wallet is always the page as it is on the site.', checked_at: null, withdrawn: false, update_now: false }),
};

Object.defineProperty(window, 'goose', { value: Object.freeze({   // fixed: no later script can replace it or its functions
  call(name, args = {}) {
    const fn = COMMANDS[name] || desktop;
    return Promise.resolve().then(() => fn(args && typeof args === 'object' ? args : {})).catch((e) => {
      throw e && e.code !== undefined ? e : fail(e && e.message ? e.message : String(e));
    });
  },
  on(event, fn) { (listeners[event] = listeners[event] || []).push(fn); },
}) });
document.documentElement.classList.add('web');
tick();
