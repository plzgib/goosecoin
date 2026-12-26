// What the Explorer, Pool and Leaderboard tabs read, checked and cut down in the browser as the desktop wallet does it
// (goose-wallet-app explorer.rs and the pool_* functions of backend.rs). Read only: nothing here signs or sends.
//
// A block from the node is shown only when its id is the hash of its own header, its body is the one the header's body
// root names, and it is the block asked for. That ties every send shown to the block id the node gives; it does not
// prove the block is on the real chain (no proof of work, parent or signature is checked, as in the desktop's light
// mode): the one node the page talks to is trusted for that, as for balances. From the goose pool only numbers,
// addresses that read and short cleaned names reach a screen.
import * as W from './core.js';

// ------------------------------------------------------------------ blocks (01 §5, §6, §7; format-1 headers only)
export const HEADER_LEN = 194;
const PK_LEN = 1312, SIG_LEN = 2420, TX_SEND = 0x01, TX_ORACLE_SET = 0x04;
const MIN_SPLIT = 36, MIN_SNAPSHOT = 60, MIN_CONFIRM = 37, MIN_ENTRY = 16, MIN_TX = 2431;
const MAX_MILLI = 2n ** 63n - 1n, ORACLE_COUNT = 3, ORACLE_SET_K = 2;
/** The content limits of 06 §1 that check_content uses: the same on goosecoin-main and its rehearsal network. */
export const MAIN_LIMITS = { maxSplit: 1024, maxTxs: 80, maxWeight: 1000000000, maxSnapConfirms: 2048, maxSnapEntries: 2048, projects: [1] };

class Reader {
  constructor(b) { this.b = b; this.pos = 0; this.v = new DataView(b.buffer, b.byteOffset, b.byteLength); }
  left() { return this.b.length - this.pos; }
  take(n) { if (n > this.left()) throw new Error('the block ends too soon'); const s = this.b.subarray(this.pos, this.pos + n); this.pos += n; return s; }
  u8() { return this.take(1)[0]; }
  u32() { const x = this.v.getUint32((this.take(4), this.pos - 4), true); return x; }
  u64() { const x = this.v.getBigUint64((this.take(8), this.pos - 8), true); return x; }
  count(min) { const n = this.u32(); if (n * min > this.left()) throw new Error('a count needs more bytes than remain'); return n; }
}

function header(b) {
  const r = new Reader(b);
  return { version: r.v.getUint16(0, true), height: (r.take(2), r.u64()), prev: r.take(32), time: r.u64(), target: r.take(32), miner: r.take(32),
    bodyRoot: r.take(32), stateRoot: r.take(32), extranonce: r.u64(), nonce: r.u64() };
}

// 01 §8 stage 1: where each section and entry starts and ends (the desktop's frame_body)
function frame(data) {
  const r = new Reader(data);
  const split = [];
  for (let n = r.count(MIN_SPLIT); n > 0; n--) split.push({ addr: r.take(32), weight: r.u32() });
  const splitEnd = r.pos;
  if (r.u8() !== 1) throw new Error('sci_version is not a known value');
  const snapshots = [];
  for (let n = r.count(MIN_SNAPSHOT); n > 0; n--) {
    const sn = { ver: r.u8(), kind: r.u8(), project: r.u8(), confirms: [], entries: [] };
    r.take(48);   // export_time, base_height, file_hash
    for (let c = r.count(MIN_CONFIRM); c > 0; c--) sn.confirms.push({ user: r.u32(), how: (r.take(32), r.u8()) });
    for (let e = r.count(MIN_ENTRY); e > 0; e--) sn.entries.push({ user: r.u32(), milli: r.u64(), team: r.u32() });
    let signers = r.u8(), k = 0;
    for (; signers; signers >>= 1) k += signers & 1;
    r.take(k * SIG_LEN);
    snapshots.push(sn);
  }
  const sciEnd = r.pos;
  const txs = [];
  for (let n = r.count(MIN_TX); n > 0; n--) {
    const t0 = r.pos, type = r.u8();
    let tx;
    if (type === TX_SEND) {
      const from = r.take(32), to = r.take(32), amount = r.u64(), fee = r.u64(), nonce = r.u64();
      const coreEnd = r.pos;
      if (nonce === 0n) r.take(PK_LEN);
      r.take(SIG_LEN);
      tx = { kind: 'send', from, to, amount, fee, core: data.subarray(t0, coreEnd) };
    } else if (type === TX_ORACLE_SET) {
      r.take(8);
      const k = r.u8(), count = r.u8();
      if (count * PK_LEN > r.left()) throw new Error('a count needs more bytes than remain');
      const keys = [];
      for (let i = 0; i < count; i++) keys.push(r.take(PK_LEN));
      tx = { kind: 'admin', k, keys, core: data.subarray(t0, r.pos) };
      r.take(SIG_LEN);
    } else {
      throw new Error('a transaction of a type the rules do not know');
    }
    tx.raw = data.subarray(t0, r.pos);
    txs.push(tx);
  }
  if (r.left() !== 0) throw new Error('bytes left over after the last transaction');
  return { split, snapshots, splitBytes: data.subarray(0, splitEnd), science: data.subarray(splitEnd, sciEnd), txs };
}

// byte strings in order, as Rust compares them
function cmpBytes(a, b) {
  for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return a[i] - b[i];
  return a.length - b.length;
}
const ascending = (list, cmp) => list.every((x, i) => i === 0 || cmp(list[i - 1], x) < 0);

// 01 §8 stage 2 (the desktop's check_content): counts, order and ranges
function checkContent(L, f) {
  if (f.split.length > L.maxSplit || f.snapshots.length > 1 || f.txs.length > L.maxTxs) throw new Error('count over its maximum');
  if (!ascending(f.split, (a, b) => cmpBytes(a.addr, b.addr))) throw new Error('split not strictly ascending');
  if (f.split.some((e) => e.weight < 1 || e.weight > L.maxWeight)) throw new Error('weight out of range');
  for (const sn of f.snapshots) {
    if (sn.confirms.length > L.maxSnapConfirms || sn.entries.length > L.maxSnapEntries) throw new Error('count over its maximum');
    if (sn.ver !== 1 || sn.kind !== 1 || !L.projects.includes(sn.project)) throw new Error('snapshot ver, kind or project out of range');
    if (!ascending(sn.confirms, (a, b) => a.user - b.user)) throw new Error('confirms not strictly ascending');
    if (sn.confirms.some((c) => c.user < 1 || c.how > 2)) throw new Error('confirm user_id or how out of range');
    if (!ascending(sn.entries, (a, b) => a.user - b.user)) throw new Error('entries not strictly ascending');
    if (sn.entries.some((e) => e.milli > MAX_MILLI)) throw new Error('milli over 2^63 - 1');
  }
  for (const t of f.txs) {
    if (t.kind !== 'admin') continue;
    if (t.keys.length !== ORACLE_COUNT) throw new Error('oracle set count is not 3');
    if (t.k !== ORACLE_SET_K) throw new Error('oracle set k is not 2');
    if (!ascending(t.keys, cmpBytes)) throw new Error('oracle keys not strictly ascending');
  }
}

// 01 §6.4: body_root = H("body", H("split") || H("science") || H("txs", u32(n) || H("tx", raw)...))
function bodyRoot(netId, f) {
  const u32 = new Uint8Array(4);
  new DataView(u32.buffer).setUint32(0, f.txs.length, true);
  const txs = W.taggedHash(netId, 'txs', W.concat(u32, ...f.txs.map((t) => W.taggedHash(netId, 'tx', t.raw))));
  return W.taggedHash(netId, 'body', W.concat(W.taggedHash(netId, 'split', f.splitBytes), W.taggedHash(netId, 'science', f.science), txs));
}

export const blockId = (netId, headerBytes) => W.hex(W.taggedHash(netId, 'block', headerBytes));
const sameBytes = (a, b) => a.length === b.length && a.every((x, i) => x === b[i]);

/**
 * A whole block from its bytes: its id (the hash of its header), the header's numbers and its sends. Throws when the
 * bytes do not read (frame_body and check_content, as the desktop's decode_block) or the body is not the one the
 * header names.
 */
export function readBlock(netId, bytes, limits = MAIN_LIMITS) {
  if (!(bytes instanceof Uint8Array) || bytes.length < HEADER_LEN) throw new Error('the block is shorter than a header');
  const hb = bytes.subarray(0, HEADER_LEN);
  const h = header(hb);
  const f = frame(bytes.subarray(HEADER_LEN));
  checkContent(limits, f);
  if (!sameBytes(bodyRoot(netId, f), h.bodyRoot)) throw new Error('the block\'s sends are not the ones its header names');
  return { id: blockId(netId, hb), height: h.height, time: h.time, prev: W.hex(h.prev), miner: h.miner, target: h.target, size: bytes.length, split: f.split,
    txs: f.txs.map((t) => ({ ...t, id: W.hex(W.taggedHash(netId, 'txid', t.core)) })) };
}

// The answers of chain.blocks, chain.block, chain.tx, chain.address and chain.stats (UI-CONTRACT.md), as explorer.rs writes them
const num = (x) => Number(x);   // heights and times: a chain reaches neither 2^53 blocks nor seconds
export function txView(t, height, block, show) {
  return t.kind === 'send'
    ? { id: t.id, kind: 'send', from: W.encodeAddress(t.from), to: W.encodeAddress(t.to), amount_goose: show(t.amount), fee_goose: show(t.fee), height: num(height), block }
    : { id: t.id, kind: 'admin', from: null, to: null, amount_goose: '0', fee_goose: '0', height: num(height), block };
}
export const summary = (b) => ({ id: b.id, height: num(b.height), time: num(b.time), miner: W.encodeAddress(b.miner), tx_count: b.txs.length });
export const detail = (b, confirmations, show) => ({ ...summary(b), prev: b.prev, confirmations, size_bytes: b.size,
  split: b.split.map((m) => ({ address: W.encodeAddress(m.addr), weight: m.weight })), txs: b.txs.map((t) => txView(t, b.height, b.id, show)) });
// the first block is made by the rules, not mined: it has no bytes to read
export function genesis(net, full) {
  const g = { id: net.chainId, height: 0, time: net.genesisTime, miner: null, tx_count: 0 };
  return full ? { ...g, prev: null, confirmations: null, size_bytes: 0, split: [], txs: [] } : g;
}

// ------------------------------------------------------------------ the Explorer's commands (backend.rs chain_*)
const MAX_SUPPLY = 1000000000000000n, EMISSION_K = 4549684n, BLOCK_TIME = 30n;   // 06 §1: the same on goosecoin-main and its rehearsal network
const ADDRESS_PAGE = 25;   // the sends that fill a page of chain.address, and the most blocks it reads for one
/** The 32 bytes of a goose1... address, or an error in words. That form only: the hex form has no checksum. */
export function goose1(text) {
  text = String(text).trim();
  const a = text.toLowerCase().startsWith('goose1') ? W.decodeAddress(text) : null;
  if (!a) throw new Error(text.startsWith('goose1') ? 'this address has a typo: check it letter by letter' : 'a GOOSE address starts with goose1');
  return a;
}
// what the chain itself calls an address (a web wallet's networks have no dev share, so no dev wallet either)
const addressName = (a) => (W.addrClass(a) === 'reserved' && ['burn', 'pool', 'vault'][a[31]]) || null;
// the heights of a /api/history answer: whole numbers under `before`, each below the one before it, none the first block's
function heightsUnder(v, before) {
  let under = before ?? Infinity;
  const ok = Array.isArray(v) && v.every((x) => { const h = typeof x === 'string' && /^\d{1,15}$/.test(x) ? Number(x) : 0; const fits = h >= 1 && h < under; under = h; return fits; });
  if (!ok) throw new Error("the node's history does not read");
  return v.map(Number);
}
/**
 * chain.blocks, chain.block, chain.tx, chain.address and chain.stats for one node. `io`: net (NET_ID), chainId (hex), genesisTime,
 * show (base units to GOOSE text), tip() (the node's height, its CHAIN_ID checked), status() ({ height, raw: its whole answer }, checked too), account(addr) ({ height, balance,
 * locked, sends }: what 32 bytes of address hold in base units, and the sends it made), get(path) (the node's JSON
 * answer, or throws) and getOrNone(path) (the same, null for 404 not_found).
 */
export function explorer(io) {
  // a count of confirmations as Rust's num_text reads it: text that parses as a u64 ("+5" and leading zeros too), or a
  // whole number; anything else 0
  const numText = (v) => {
    if (typeof v === 'string') { if (!/^\+?\d+$/.test(v) || v.length > 100) return 0; const n = BigInt(v.replace('+', '')); return n < 2n ** 64n ? Number(n) : 0; }
    return Number.isSafeInteger(v) && v >= 0 ? v : 0;
  };
  function hexId(v) {
    const s = typeof v === 'string' ? W.rustTrim(v).toLowerCase() : null;
    if (s === null) throw new Error('an id is 64 letters and digits');
    if (!/^[0-9a-f]{64}$/.test(s)) throw new Error('an id is 64 letters and digits (0 to 9, a to f)');
    return s;
  }
  // One block from the node (query height=N or id=hex), believed only when its id is the hash of its own header, its
  // body is the one the header names, and it is the block asked for. null when the node has no such block.
  async function nodeBlock(query, height = null, want = null) {
    const o = await io.getOrNone('/api/block?' + query);
    if (!o) return null;
    if (typeof o.id !== 'string') throw new Error("the node's answer has no block id");
    if (typeof o.block !== 'string') throw new Error("the node's answer has no block");
    if (!/^(?:[0-9a-f]{2})+$/.test(o.block)) throw new Error("the node's block is not hex");
    let b;
    try { b = readBlock(io.net, W.unhex(o.block)); } catch { throw new Error("the node's block does not read"); }
    if (b.id !== o.id.toLowerCase() || (height !== null && b.height !== BigInt(height)) || (want !== null && want !== b.id)) {
      throw new Error('the node gave a block that is not the one asked for');
    }
    return { b, conf: numText(o.confirmations) };
  }
  async function chainBlocks(a) {
    let n = 10;
    if (a.count !== undefined && a.count !== null) {
      if (!(Number.isSafeInteger(a.count) && a.count >= 1 && a.count <= 20)) throw new Error('count is a whole number from 1 to 20');
      n = a.count;
    }
    let top;
    if (a.before === undefined || a.before === null) top = await io.tip();
    else if (Number.isSafeInteger(a.before) && a.before >= 1) top = a.before - 1;
    else throw new Error('before is a height above 0: the blocks under it are listed');
    const hs = [];
    for (let h = top; h >= Math.max(0, top - (n - 1)); h--) hs.push(h);
    // asked four at a time, read in order: the list ends at the first block the node does not have, as the desktop's does
    const blocks = [];
    for (let i = 0; i < hs.length; i += 4) {
      const part = hs.slice(i, i + 4);
      const got = await Promise.allSettled(part.map((h) => (h === 0 ? null : nodeBlock(`height=${h}`, h))));
      for (let j = 0; j < part.length; j++) {
        if (part[j] === 0) { blocks.push(genesis(io, false)); return done(blocks); }
        if (got[j].status === 'rejected') throw got[j].reason;
        if (!got[j].value) return done(blocks);
        blocks.push(summary(got[j].value.b));
      }
    }
    return done(blocks);
  }
  function done(blocks) {
    const last = blocks.length ? blocks[blocks.length - 1].height : 0;
    return { blocks, next_before: last > 0 ? last : null };
  }
  async function chainBlock(a) {
    const h = a.height ?? null, i = a.id ?? null;
    let q, height = null, want = null;
    if (h !== null && i === null) {
      if (!(Number.isSafeInteger(h) && h >= 0)) throw new Error('height is a whole number');
      q = `height=${h}`; height = h;
    } else if (h === null && a.id !== undefined) {
      want = hexId(a.id); q = `id=${want}`;
    } else {
      throw new Error('give the height or the id of the block');
    }
    if (height === 0 || want === io.chainId) return genesis(io, true);
    const r = await nodeBlock(q, height, want);
    if (!r) throw new Error('No such block on the chain.');
    return detail(r.b, r.conf, io.show);
  }
  async function chainTx(a) {
    if (a.id === undefined) throw new Error('id is missing');
    const id = hexId(a.id);
    const o = await io.get('/api/tx?id=' + id);
    if (o.status === 'mined') {
      if (typeof o.block !== 'string') throw new Error("the node's answer has no block");
      const bid = hexId(o.block);
      const r = await nodeBlock('id=' + bid, null, bid);
      if (!r) throw new Error('the block of this send is no longer on the chain');
      const at = r.b.txs.findIndex((x) => x.id === id);
      if (at < 0) throw new Error('the block the node named does not hold this send');
      return { ...txView(r.b.txs[at], r.b.height, r.b.id, io.show), time: num(r.b.time), confirmations: numText(o.confirmations), place: at + 1, tx_count: r.b.txs.length, status: 'mined' };
    }
    return { id, status: o.status === 'waiting' ? 'waiting' : 'unknown' };
  }
  // what an address holds, and its sends, newest first: those in the blocks under `before` that the node's /api/history
  // names, each block read and checked as chain.block does. A page ends with the block that fills it, or after 25 blocks.
  async function chainAddress(a) {
    if (typeof a.addr !== 'string') throw new Error('addr is missing');
    const who = goose1(a.addr), before = a.before ?? null;
    if (before !== null && !(Number.isSafeInteger(before) && before >= 1)) throw new Error('before is a height above 0: the blocks under it are listed');
    const acc = await io.account(who);
    const o = await io.getOrNone('/api/history?addr=' + W.hex(who) + (before === null ? '' : '&before=' + before));   // null: a node from before 1.0.6 has no such call
    const hs = o ? heightsUnder(o.heights, before) : [], sends = [], n = ADDRESS_PAGE;
    let read = 0;
    while (read < hs.length && read < n && sends.length < n) {
      const part = hs.slice(read, Math.min(read + 4, n));   // four at a time, as chain.blocks asks them
      const got = await Promise.allSettled(part.map((h) => nodeBlock(`height=${h}`, h)));
      for (const g of got) {
        if (sends.length >= n) break;
        if (g.status === 'rejected') throw g.reason;
        read++;
        if (!g.value) continue;   // a block that left the chain meanwhile took its sends along
        const { b, conf } = g.value;
        for (const t of b.txs.slice().reverse()) if (t.kind === 'send' && (sameBytes(t.from, who) || sameBytes(t.to, who))) sends.push({ ...txView(t, b.height, b.id, io.show), time: num(b.time), confirmations: conf });
      }
    }
    return { address: W.encodeAddress(who), name: addressName(who), balance_goose: io.show(acc.balance), locked_goose: io.show(acc.locked), sends_made: num(acc.sends),
      height: acc.height, history: !!o, sends, next_before: read < hs.length ? hs[read - 1] : null };
  }
  // the chain's totals and today's, as the node counts them: only sums that hold are told. The hash rate is what finds a block
  // as hard as the newest one every 30 seconds, read from that block's own header
  async function chainStats() {
    const { height, raw } = await io.status(), units = (o, k) => (typeof o[k] === 'string' && /^\d{1,19}$/.test(o[k]) ? BigInt(o[k]) : null), mined = units(raw, 'mined'), next = units(raw, 'next_reward');
    if (mined === null || mined > MAX_SUPPLY || next !== (MAX_SUPPLY - mined) / EMISSION_K) throw new Error("the node's totals don't add up");
    const tip = height === 0 ? null : await nodeBlock('id=' + hexId(raw.tip), height, hexId(raw.tip));
    const out = { height, hashrate: tip && num(2n ** 256n / (BigInt('0x' + W.hex(tip.b.target)) + 1n) / BLOCK_TIME), mined_goose: io.show(mined), max_goose: io.show(MAX_SUPPLY), next_reward_goose: io.show(next), burned_goose: null, today: null };
    const d = await io.get('/api/stats').catch(() => null); if (!d) return out;   // the node is still counting, or it does not count
    const all = units(d, 'mined'), burned = units(d, 'burned_all'), [sends, sent, fees, gone] = ['txs', 'sent', 'fees', 'burned'].map((k) => units(d, k + '_today'));
    if ([all, burned, sends, sent, fees, gone].includes(null) || all > MAX_SUPPLY || burned > all || units(d, 'circulating') !== all - burned) return out;
    return { ...out, burned_goose: io.show(burned), today: { complete: d.complete === true, sends: num(sends), sent_goose: io.show(sent), fees_goose: io.show(fees), burned_goose: io.show(gone) } };
  }
  return { blocks: chainBlocks, block: chainBlock, tx: chainTx, address: chainAddress, stats: chainStats };
}

// ------------------------------------------------------------------ an explorer server (explorer.read; INTERFACE.md §3)
// Each call: its name | what it is asked with ("?": may be left out) | what its answer holds; after a colon, what each
// row of a list holds. explorer.rs has the same lines.
export const EXPLORER_CALLS = [
  'overview||height id time tip mined burned circulating max_supply next_reward holders addresses sends sent fees fees_burned fees_to_pool',
  'address|addr|height addr name balance locked_pool locked_vault sends_out sends_in sent received fees mined blocks_mined science_pool science_vault unlocked first last first_from',
  'history|addr kind? before?|height addr next lines:kind,height,time,amount,id?,from?,to?,fee?,day?,blocks?',
  'days|addr?|height addr? days:day,sent,fees,mined,blocks?,sends?,burned?,active?,new?,hashes?,science?,balance?,received?,unlocked?',
  'blocks|before?|height next blocks:height,id,time,miner,pool,paid,sends,size,reward,fees',
  'block|height|height id reward to_pool to_vault fees fees_burned fees_to_pool granted_pool granted_vault miners:addr,amount',
  'sends|before?|height next sends:id,height,time,from,to,amount,fee',
  'top||height top:addr,name,balance,locked,share',
  'waiting|addr?|height sends:id,from,to,amount,fee',
].map((l) => l.split('|'));
const NAMES = ['pool', 'vault', 'burn', 'dev'], KINDS = ['all', 'in', 'out', 'mined', 'science'], LINES = ['in', 'out', 'mined', 'pool', 'vault', 'unlocked', 'reward', 'fees', 'paid', 'send', 'science'];
const UNREAD = "the explorer server's answer does not read";
const isAddr = (v) => { const a = typeof v === 'string' && W.decodeAddress(v); return !!a && W.encodeAddress(a) === v; };   // as it is written, letter for letter
const number = (v) => typeof v === 'string' && /^\d{1,30}$/.test(v);

// the named fields of one object, each checked by what it is; anything else in it is left behind
function shaped(o, fields, by = ' ') {
  if (!obj(o)) throw new Error(UNREAD);
  const out = {};
  for (const f of fields.split(by)) {
    const [, name, may, rows] = /^(\w+)(\??):?(.*)$/.exec(f), v = o[name];
    if (v === undefined && may) continue;
    if (rows ? !Array.isArray(v) || v.length > 1024 : !fits(name, v)) throw new Error(UNREAD);
    out[name] = rows ? v.map((r) => shaped(r, rows, ',')) : obj(v) ? shaped(v, name === 'first_from' ? 'kind addr? id?' : 'height time') : v;
  }
  return out;
}
function fits(name, v) {
  switch (name) {
    case 'first': case 'last': case 'first_from': return v === null || obj(v);
    case 'next': return v === null || number(v);
    case 'name': return v === null || NAMES.includes(v);
    case 'kind': return LINES.includes(v);
    case 'pool': return typeof v === 'boolean';
    case 'id': return typeof v === 'string' && /^[0-9a-f]{64}$/.test(v);
    case 'addr': case 'from': case 'to': case 'miner': return isAddr(v);
    case 'share': return typeof v === 'string' && /^\d{1,3}\.\d{4}$/.test(v);
    default: return number(v);
  }
}
/**
 * explorer.read: one of the calls above, asked of an explorer server by `ask(path)` ({ status, o }: the JSON object or
 * null). { off: true } when the server has no such calls; throws in words when it is down, not ready or does not read.
 */
export async function explorerRead(a, ask) {
  const { what, ...given } = a, call = EXPLORER_CALLS.find((c) => c[0] === what);
  if (!call) throw new Error('what is one of ' + EXPLORER_CALLS.map((c) => c[0]).join(', '));
  const args = {}, takes = call[1].split(' ').filter(Boolean);
  for (const [k, v] of Object.entries(given)) {
    if (v === null || v === undefined) continue;
    if (!takes.includes(k) && !takes.includes(k + '?')) throw new Error(`${what} takes no ${k}`);
    if (k === 'addr') args.addr = W.encodeAddress(goose1(v));
    else if (k === 'kind' ? KINDS.includes(v) : /^\d{1,19}$/.test(String(v))) args[k] = String(v);
    else throw new Error(k === 'kind' ? 'kind is one of ' + KINDS.join(', ') : `${k} is a whole number`);
  }
  for (const k of takes) if (!k.endsWith('?') && !(k in args)) throw new Error(`${k} is missing`);
  const { status, o } = await ask(`/api/explorer/${what}` + (Object.keys(args).length ? '?' + new URLSearchParams(args) : ''));
  if (status === 404) { if (what === 'block') throw new Error('the explorer server has no such block'); return { off: true }; }
  if (status !== 200) {
    if (status === 400 && o?.error === 'bad_request') throw new Error('this page of the list is too old: open its first page');
    if (o?.error === 'not_ready') throw new Error('the explorer server is still reading the chain');
    if (o?.error === 'explorer_stopped') throw new Error('the explorer server stopped: its own check of the numbers failed');
    throw new Error('the explorer server is busy: try again in a moment');
  }
  if (o?.ok !== true) throw new Error(UNREAD);
  const out = shaped(o, call[2]);
  if (((what === 'days' || out.addr !== undefined) && out.addr !== args.addr)
      || (what === 'block' && out.height !== args.height)) throw new Error(UNREAD);   // about something else than was asked
  return out;
}

// ------------------------------------------------------------------ the goose pool's numbers (backend.rs pool_*)
export const POOL_LIST_MAX = 200, POOL_SCIENCE_MAX = 100, POOL_GPU_CHARS = 64, POOL_NAME_CHARS = 40, POOL_DAYS_MAX = 60,
  POOL_LADDER_MAX = 30, POOL_HOURS_MAX = 25, POOL_BLOCKS_MAX = 10;
const BIG = 2 ** 53 - 1;
// a whole number that is there (null for missing, a fraction, a negative or text), no larger than a screen shows exactly
// (JSON.parse cannot tell 5 from 5.0, so a whole number written with a point reads as whole here and 0 on the desktop;
// a 1e999 reads Infinity, so one field reads null where the desktop refuses the whole page. Neither shows a wrong number.)
const whole = (v) => (typeof v === 'number' && Number.isInteger(v) && v >= 0 && !Object.is(v, -0) && v <= 2 ** 64 ? Math.min(v, BIG) : null);
const count = (v) => whole(v) ?? 0;
const f64 = (v) => (typeof v === 'number' && Number.isFinite(v) ? v : null);
const amount = (v) => { const x = f64(v); return x !== null && x >= 0 && x <= 9.0e15 ? x : null; };
const part = (v) => { const x = f64(v); return x !== null && x >= 0 && x <= 1 ? x : null; };
const obj = (v) => (v !== null && typeof v === 'object' && !Array.isArray(v));
const arr = (v) => (Array.isArray(v) ? v : []);
const three = (v) => ({ day: count(v?.day), week: count(v?.week), all: count(v?.all) });
// a goose1 address from the pool's 64 lowercase hex digits, or null
function poolAddr(v) {
  if (typeof v !== 'string' || !/^[0-9a-f]{64}$/.test(v)) return null;
  return W.encodeAddress(W.unhex(v, 32));
}

function poolMiner(m, mine) {
  if (!obj(m)) return null;
  const address = poolAddr(m.addr);
  if (!address) return null;
  const h = f64(m.hashrate);
  return { you: mine === address, address, shares: three(m.shares), blocks: three(m.blocks),
    uptime: { day: part(m.uptime?.day) ?? 0, week: part(m.uptime?.week) ?? 0 }, last_share: count(m.last_share),
    hashrate: h !== null && h >= 0 ? h : null, cut: part(m.cut) };
}

function poolHours(v) {
  const rows = arr(v).filter(obj).map((h) => {
    const t = whole(h.t), s = whole(h.seconds), work = amount(h.work);
    if (!(t > 0) || !(s >= 1 && s <= 3600) || work === null) return null;
    return { t, seconds: s, work, blocks: count(h.blocks), expected: amount(h.expected) ?? 0 };
  }).filter(Boolean);
  return rows.slice(Math.max(0, rows.length - POOL_HOURS_MAX));
}

function poolBlocks(v, mine) {
  return arr(v).filter(obj).map((b) => {
    const address = poolAddr(b.addr), height = whole(b.height);
    if (!address || !(height > 0)) return null;
    const e = amount(b.effort);
    return { height, time: count(b.time), you: mine === address, address, effort: e !== null && e <= 1000 ? e : null, reward: whole(b.reward) };
  }).filter(Boolean).slice(0, POOL_BLOCKS_MAX);
}

/** `pool.stats` from the pool's `GET /pool/stats`; `mine` is the open wallet's goose1 address, or null. */
export function poolStats(o, mine) {
  const list = arr(o.miners).map((m) => poolMiner(m, mine)).filter(Boolean).filter((m, i) => i < POOL_LIST_MAX || m.you);
  const p = obj(o.pool) ? o.pool : {};
  const luck = p.luck_24h, paid = p.paid_today, vault = p.vault;
  const v = obj(vault) ? [whole(vault.height), whole(vault.time), whole(vault.set_aside)] : null;
  return {
    time: count(o.time), hashrate: count(p.hashrate), miners: count(p.miners), sessions: count(p.sessions),
    miners_all_time: count(p.miners_all_time), window_shares: count(p.window_shares), blocks_found: count(p.blocks_found),
    shares: three(p.shares), blocks: three(p.blocks), list,
    reward: whole(p.reward), miners_part: whole(p.miners_part), dev_share: typeof p.dev_share === 'boolean' ? p.dev_share : null,
    hours: poolHours(p.hours),
    luck_24h: obj(luck) ? { blocks: count(luck.blocks), expected: amount(luck.expected) ?? 0 } : null,
    recent_blocks: poolBlocks(p.recent_blocks, mine),
    paid_today: obj(paid) ? { blocks: count(paid.blocks), miners: count(paid.miners) } : null,
    vault: v && v.every((x) => x !== null) ? { height: v[0], time: v[1], set_aside: v[2] } : null,
  };
}

// A public Kessler@Home name (a worker's or a team's): plain text to show, never an identity. As backend.rs
// pool_worker_name: control, format and invisible characters go, spacing becomes one space, at most two combining
// marks on a letter, POOL_NAME_CHARS characters at most; nothing left reads null.
const within = (c, ranges) => ranges.some(([a, b = a]) => c >= a && c <= b);
const HIDDEN = [[0, 0x1f], [0x7f, 0x9f], [0xad], [0x34f], [0x61c], [0x115f], [0x1160], [0x17b4], [0x17b5], [0x180b, 0x180f], [0x200b, 0x200f],
  [0x202a, 0x202e], [0x2060, 0x206f], [0x2800], [0x3164], [0xe000, 0xf8ff], [0xfe00, 0xfe0f], [0xfeff], [0xffa0], [0xfff0, 0xffff],
  [0x1d173, 0x1d17a], [0xe0000, 0xe0fff], [0xf0000, 0x10ffff], [0xd800, 0xdfff]];   // the last: a lone surrogate half
const MARKS = [[0x300, 0x36f], [0x1ab0, 0x1aff], [0x1dc0, 0x1dff], [0x20d0, 0x20ff], [0xfe20, 0xfe2f]];
export function cleanName(v) {
  if (typeof v !== 'string') return null;
  let out = '', marks = 0;
  for (const ch of Array.from(v).slice(0, 400)) {
    const c = ch.codePointAt(0);
    if (W.isRustSpace(c)) {
      if (out && !out.endsWith(' ')) out += ' ';
    } else if (within(c, MARKS)) {
      marks++;
      if (marks <= 2 && out && !out.endsWith(' ')) out += ch;
      continue;
    } else if (!within(c, HIDDEN)) {
      out += ch;
    }
    marks = 0;
  }
  const name = Array.from(out.replace(/^ +| +$/g, '')).slice(0, POOL_NAME_CHARS).join('').replace(/ +$/, '');
  return name ? name : null;
}

function poolWorker(w) {
  let gpu = W.rustTrim(Array.from(typeof w.gpu === 'string' ? w.gpu : '').slice(0, POOL_GPU_CHARS).join(''));
  if (!/^[A-Za-z0-9 ._()+\-/]*$/.test(gpu)) gpu = '';
  const s = f64(w.credit_hour);
  const day = (k) => (whole(w[k]) > 0 ? whole(w[k]) : null);   // 0 is "no time": unknown, never 1 January 1970
  return { name: cleanName(w.name), gpu: gpu || null, credit: count(w.credit), credit_hour: s !== null && s >= 0 ? Math.round(Math.min(s, 1e12) * 10) / 10 : 0,
    last_seen: day('last_seen'), first_seen: day('first_seen') };
}

/** `pool.science` from a ready `GET /pool/science`. */
export function poolScience(o) {
  const ws = arr(o.workers).filter(obj).map(poolWorker);
  // a day later than the pool's own clock (plus a day) is not a day it saw: it reads unknown
  const latest = Math.max(count(o.time), count(o.updated));
  if (latest > 0) for (const w of ws) for (const k of ['first_seen', 'last_seen']) if (w[k] !== null && w[k] > latest + 86400) w[k] = null;
  ws.sort((a, b) => b.credit_hour - a.credit_hour);
  ws.length = Math.min(ws.length, POOL_SCIENCE_MAX);
  return { ready: true, team: 79, time: count(o.time), updated: count(o.updated), count: Math.max(count(o.count), ws.length), workers: ws };
}

/** `pool.team` from a ready `GET /pool/team` (where Kessler@Home team 79 stands, and the ladder around it). */
export function poolTeam(o) {
  const day = (d) => {
    if (!obj(d)) return null;
    const dd = count(d.day), rank = count(d.rank);
    return dd > 0 && rank > 0 ? { day: dd, rank, teams: count(d.teams), credit: count(d.credit) } : null;
  };
  const all = arr(o.history).map(day).filter(Boolean);
  const rung = (r) => {
    if (!obj(r)) return null;
    const rank = count(r.rank);
    return rank > 0 ? { rank, name: cleanName(r.name), credit: count(r.credit), recent_credit: count(r.recent_credit), us: r.us === true } : null;
  };
  return { ready: true, team: 79, rank: count(o.rank), rank_recent: count(o.rank_recent), teams: count(o.teams), credit: count(o.credit),
    recent_credit: count(o.recent_credit), gap_ahead: whole(o.gap_ahead), created: whole(o.created), updated: count(o.updated),
    first: day(o.first), history: all.slice(Math.max(0, all.length - POOL_DAYS_MAX)), ladder: arr(o.ladder).slice(0, POOL_LADDER_MAX).map(rung).filter(Boolean) };
}
