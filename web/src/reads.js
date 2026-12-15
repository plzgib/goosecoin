// What the Explorer, Pool and Leaderboard tabs read, checked and cut down in the browser as the desktop wallet does it
// (goose-wallet-app explorer.rs and the pool_* functions of backend.rs). Read only: nothing here signs or sends.
//
// A block from the node is believed only when its id is the hash of its own header, and its sends only when the
// header's body root is the hash of the body: a node can hide a block, never change one. From the goose pool only
// numbers, addresses that read and short cleaned names reach a screen.
import * as W from './wallet-core.js';

// ------------------------------------------------------------------ blocks (01 §5, §6, §7; format-1 headers only)
export const HEADER_LEN = 194;
const PK_LEN = 1312, SIG_LEN = 2420, TX_SEND = 0x01, TX_ORACLE_SET = 0x04;
const MIN_SPLIT = 36, MIN_SNAPSHOT = 60, MIN_CONFIRM = 37, MIN_ENTRY = 16, MIN_TX = 2431;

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
  for (let n = r.count(MIN_SPLIT); n > 0; n--) r.take(36);
  const splitEnd = r.pos;
  if (r.u8() !== 1) throw new Error('sci_version is not a known value');
  for (let n = r.count(MIN_SNAPSHOT); n > 0; n--) {
    r.take(51);
    for (let c = r.count(MIN_CONFIRM); c > 0; c--) r.take(37);
    for (let e = r.count(MIN_ENTRY); e > 0; e--) r.take(16);
    let signers = r.u8(), k = 0;
    for (; signers; signers >>= 1) k += signers & 1;
    r.take(k * SIG_LEN);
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
      r.take(9);
      const keys = r.u8();
      if (keys * PK_LEN > r.left()) throw new Error('a count needs more bytes than remain');
      r.take(keys * PK_LEN);
      tx = { kind: 'admin', core: data.subarray(t0, r.pos) };
      r.take(SIG_LEN);
    } else {
      throw new Error('a transaction of a type the rules do not know');
    }
    tx.raw = data.subarray(t0, r.pos);
    txs.push(tx);
  }
  if (r.left() !== 0) throw new Error('bytes left over after the last transaction');
  return { split: data.subarray(0, splitEnd), science: data.subarray(splitEnd, sciEnd), txs };
}

// 01 §6.4: body_root = H("body", H("split") || H("science") || H("txs", u32(n) || H("tx", raw)...))
function bodyRoot(netId, f) {
  const u32 = new Uint8Array(4);
  new DataView(u32.buffer).setUint32(0, f.txs.length, true);
  const txs = W.taggedHash(netId, 'txs', W.concat(u32, ...f.txs.map((t) => W.taggedHash(netId, 'tx', t.raw))));
  return W.taggedHash(netId, 'body', W.concat(W.taggedHash(netId, 'split', f.split), W.taggedHash(netId, 'science', f.science), txs));
}

export const blockId = (netId, headerBytes) => W.hex(W.taggedHash(netId, 'block', headerBytes));
const sameBytes = (a, b) => a.length === b.length && a.every((x, i) => x === b[i]);

/**
 * A whole block from its bytes: its id (the hash of its header), the header's numbers and its sends. Throws when the
 * bytes do not read or the body is not the one the header names.
 */
export function readBlock(netId, bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.length < HEADER_LEN) throw new Error('the block is shorter than a header');
  const hb = bytes.subarray(0, HEADER_LEN);
  const h = header(hb);
  const f = frame(bytes.subarray(HEADER_LEN));
  if (!sameBytes(bodyRoot(netId, f), h.bodyRoot)) throw new Error('the block\'s sends are not the ones its header names');
  return { id: blockId(netId, hb), height: h.height, time: h.time, prev: W.hex(h.prev), miner: h.miner, size: bytes.length,
    txs: f.txs.map((t) => ({ ...t, id: W.hex(W.taggedHash(netId, 'txid', t.core)) })) };
}

// The answers of chain.blocks, chain.block and chain.tx (UI-CONTRACT.md), as explorer.rs writes them
const num = (x) => Number(x);   // heights and times: a chain reaches neither 2^53 blocks nor seconds
export function txView(t, height, block, show) {
  return t.kind === 'send'
    ? { id: t.id, kind: 'send', from: W.encodeAddress(t.from), to: W.encodeAddress(t.to), amount_goose: show(t.amount), fee_goose: show(t.fee), height: num(height), block }
    : { id: t.id, kind: 'admin', from: null, to: null, amount_goose: '0', fee_goose: '0', height: num(height), block };
}
export const summary = (b) => ({ id: b.id, height: num(b.height), time: num(b.time), miner: W.encodeAddress(b.miner), tx_count: b.txs.length });
export const detail = (b, confirmations, show) => ({ ...summary(b), prev: b.prev, confirmations, size_bytes: b.size, txs: b.txs.map((t) => txView(t, b.height, b.id, show)) });
// the first block is made by the rules, not mined: it has no bytes to read
export function genesis(net, full) {
  const g = { id: net.chainId, height: 0, time: net.genesisTime, miner: null, tx_count: 0 };
  return full ? { ...g, prev: null, confirmations: null, size_bytes: 0, txs: [] } : g;
}

// ------------------------------------------------------------------ the goose pool's numbers (backend.rs pool_*)
export const POOL_LIST_MAX = 200, POOL_SCIENCE_MAX = 100, POOL_GPU_CHARS = 64, POOL_NAME_CHARS = 40, POOL_DAYS_MAX = 60,
  POOL_LADDER_MAX = 30, POOL_HOURS_MAX = 25, POOL_BLOCKS_MAX = 10;
const BIG = 2 ** 53 - 1;
// a whole number that is there (null for missing, a fraction, a negative or text), no larger than a screen shows exactly
const whole = (v) => (typeof v === 'number' && Number.isInteger(v) && v >= 0 && v < 2 ** 64 ? Math.min(v, BIG) : null);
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
