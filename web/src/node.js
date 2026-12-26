// The nodes a page reads (NET.node and an optional NET.backup), asked and checked: shared by the web wallet
// (goose-web.js) and the website's explorer page (site.js). It only reads; the wallet's sends go out in goose-web.js.
import * as C from './core.js';
import * as R from './reads.js';
import NET from './net.js';

export const COIN = 100000000, FETCH_MS = 15000, NONCE_BELIEVABLE = 2 ** 48;
// the longest answers read: a node's (a whole block in hex is at most about 1 MiB) and an explorer server's
const NODE_MAX = 2 << 20, EXPLORER_MAX = 1 << 20;

export const fail = (msg, code = null) => Object.assign(new Error(msg), { code });
const unanswered = (who, hidden) => Object.assign(fail(`${who} did not answer`), { hidden });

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
  return new TextDecoder().decode(C.concat(...parts));
}
/** One question to `server`: its status, its JSON object if any, and cutOff when reading the body threw. */
export async function ask(path, who, max = NODE_MAX, server = NET.node) {
  let r;
  try { r = await fetch(server + path, { cache: 'no-store', credentials: 'omit', referrerPolicy: 'no-referrer', signal: AbortSignal.timeout(FETCH_MS) }); }
  catch (e) { throw unanswered(who, e.name === 'TypeError'); }   // hidden: no network, or no CORS header
  let t, o = null;
  try { t = await capped(r, max); } catch { return { status: r.status, o, cutOff: true }; }
  try { if (t !== null) o = JSON.parse(t); } catch { /* not JSON */ }
  return { status: r.status, o: o && typeof o === 'object' && !Array.isArray(o) ? o : null };
}
const word = (o) => String((o && o.error) || '?').replace(/[^A-Za-z0-9_]/g, '').slice(0, 32) || '?';
function answer({ status: st, o }, orNone) {
  if (orNone && st === 404 && word(o).includes('not_found')) return null;
  if (st !== 200 || !o) throw fail(`the node refused: ${word(o)}`);
  return o;
}
const STATUS = '/api/status', checks = new Map(), historyRefusal = Symbol();
let active = { address: NET.node };   // a new object on each move, even when moving back
export const inUse = () => active.address;
export async function hold() { await status(); return inUse(); }
function checkChain(s) {
  // hidden: false marks a missing answer, so read() tries the other node
  if (s.chain_id !== NET.chainId) throw Object.assign(fail("this node is on another chain: its CHAIN_ID is not this wallet's"), { hidden: false });
}
async function askAt(path, server, check) {
  try {
    const r = await ask(path, 'the node', NODE_MAX, server);
    if (r.cutOff || [502, 503, 504].includes(r.status)) throw unanswered('the node', false);
    if (path === STATUS && (check.pending || (r.status === 200 && r.o))) {
      checkChain(answer(r));
      check.pending = null;
    }
    return r;
  } catch (e) {
    if (e.hidden && path.startsWith('/api/history')) e[historyRefusal] = true;
    if (checks.get(server) === check) checks.delete(server);
    throw e;
  }
}
async function readAt(path, server) {
  let check = checks.get(server);
  if (!check) {
    check = {};
    checks.set(server, check);
    check.pending = askAt(STATUS, server, check);
  }
  if (check.pending) {
    const r = await check.pending;
    if (path === STATUS) return r;
  }
  return askAt(path, server, check);
}
async function read(path, at) {
  if (!NET.backup) return ask(path, 'the node');
  if (at !== undefined) return readAt(path, at);
  const first = active;
  try { return await readAt(path, first.address); } catch (e) {
    if (e.hidden === undefined || e[historyRefusal]) throw e;
    const other = first.address === NET.node ? NET.backup : NET.node;
    let r;
    try { r = await readAt(path, other); } catch { throw e; }
    if (active === first) active = { address: other };
    return r;
  }
}
export async function get(path, at) { return answer(await read(path, at)); }
// the same, but null when the node has no such thing (404 not_found)
async function getOrNone(path) { return answer(await read(path), true); }

export const dec = (v, what) => {
  if (typeof v !== 'string' || !/^\d{1,20}$/.test(v)) throw fail(`the node's answer has no number ${what}`);
  return C.u64(BigInt(v), what);
};
export async function status(at) {
  const s = await get(STATUS, at);
  checkChain(s);
  const h = Number(dec(s.height, 'height'));
  if (!(h < NONCE_BELIEVABLE)) throw fail("the node's height is not believable");
  const opt = (v, what) => { try { return dec(v, what); } catch { return null; } };
  const time = opt(s.time, 'time');
  // the vault's drip length only splits the balance on screen (light mode trusts the pool for balances)
  return { raw: s, height: h, time: time === null ? null : Number(time), ready: s.ready !== false, drip: opt(s.rules && s.rules.VAULT_DRIP_BLOCKS, 'drip') ?? 2880n };
}
export async function account(addr, at) {
  const a = await get('/api/account?addr=' + C.hex(addr), at);
  return { raw: a, balance: dec(a.balance, 'balance'), nonce: dec(a.nonce, 'nonce') };
}
export const show = (units) => C.showAmount(units, COIN);
// what the science vault still holds at tip h: each tranche less what its drip has paid (goose-wallet-app income.rs)
export function vaultHeld(raw, h, drip) {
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
export const vesting = (raw) => (Array.isArray(raw.vesting) ? raw.vesting : []).slice(0, 10000)
  .reduce((s, x) => { try { return s + dec(x.left, 'left'); } catch { return s; } }, 0n);

// ------------------------------------------------------------------ the explorer (read only, explorer.rs)
// /api/history came with 1.0.6. An older node refuses it with 404 not_found and no CORS header, so a browser hides that
// refusal: a node that answers for its status, and twice not for this (a slow answer is no refusal), is such a node.
async function history(path) {
  try { return await getOrNone(path); } catch (e) { if (!e.hidden) throw e; }
  await status();
  try { return await getOrNone(path); } catch (e) { if (!e.hidden) throw e; return null; }
}
/** chain.blocks, chain.block, chain.tx, chain.address and chain.stats (reads.js) over that node. */
export const explorer = R.explorer({ net: NET.net, chainId: NET.chainId, genesisTime: Number(NET.genesisTime) || 0, get,
  getOrNone: (path) => (path.startsWith('/api/history') ? history(path) : getOrNone(path)),
  tip: async () => (await status()).height, status, show,
  account: async (addr) => {
    let was, st, a;
    do {
      was = active;
      st = await status();
      a = await account(addr);
    } while (active !== was);
    return { height: st.height, balance: a.balance, sends: a.nonce, locked: vaultHeld(a.raw, st.height, st.drip) + vesting(a.raw) };
  } });
/** explorer.read (reads.js) over an explorer server (goosenode --explorer), when the page was built with one. */
export const explorerRead = (a) => (NET.explorer ? R.explorerRead(a, (path) => ask(path, 'the explorer server', EXPLORER_MAX, NET.explorer)) : { off: true });
