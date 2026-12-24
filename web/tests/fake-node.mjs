// A goosecoin node in memory, for the web wallet's tests: the calls the page makes (status, account, tx, history, block), a
// waiting list that judges a send as a node does, and blocks (real bytes, no proof of work) that take what waits. A test
// makes it wrong on purpose through its fields (`ready`, `blind`, `history`, `waiting`, `mined`, an account's numbers);
// two of them are two nodes.
import * as W from '../src/wallet-core.js';

const le = (n, size) => { const b = new Uint8Array(size); for (let i = 0, v = BigInt(n); i < size; i++, v >>= 8n) b[i] = Number(v & 255n); return b; };
const u64 = (raw, at) => BigInt('0x' + W.hex(raw.slice(at, at + 8).reverse()));

export class FakeNode {
  constructor(net, chainId) {
    Object.assign(this, { net, chainId, height: 3, ready: true, accounts: new Map(), waiting: new Map(), mined: new Map(), blocks: new Map(), history: true, posts: [], asked: [], blind: false });
  }

  account(addr) {
    if (!this.accounts.has(addr)) this.accounts.set(addr, { balance: 0n, nonce: 0n });
    return this.accounts.get(addr);
  }

  // A posted send (01 §7.1: type, from, to, amount, fee, nonce, then key and signature, which are not checked here):
  // taken when its number is the account's next one, counting what already waits, and the GOOSE is there.
  offer(raw) {
    const t = { id: W.hex(W.taggedHash(this.net, 'txid', raw.subarray(0, 89))), raw, from: W.hex(raw.subarray(1, 33)),
      to: W.hex(raw.subarray(33, 65)), amount: u64(raw, 65), fee: u64(raw, 73), nonce: u64(raw, 81) };
    this.posts.push(t);
    if (this.waiting.has(t.id) || this.mined.has(t.id)) return 'known';
    const a = this.account(t.from);
    if (t.nonce !== a.nonce + BigInt([...this.waiting.values()].filter((x) => x.from === t.from).length)) return 'E_TX_NONCE';
    if (a.balance < t.amount + t.fee) return 'E_TX_FUNDS';
    this.waiting.set(t.id, t);
    return 'accepted';
  }

  // The next block: every waiting send that still fits its account, lowest number first.
  mine() {
    this.height++;
    const txs = [];
    for (const t of [...this.waiting.values()].sort((a, b) => Number(a.nonce - b.nonce))) {
      const a = this.account(t.from);
      this.waiting.delete(t.id);
      if (t.nonce !== a.nonce || a.balance < t.amount + t.fee) continue;
      a.balance -= t.amount + t.fee;
      a.nonce++;
      this.account(t.to).balance += t.amount;
      this.mined.set(t.id, this.height);
      txs.push(t);
    }
    this.blocks.set(this.height, txs);
  }

  // A block's bytes (01 §6): the header, with its body's root, then no split, no science and its sends.
  block(height) {
    const H = (tag, ...parts) => W.taggedHash(this.net, tag, W.concat(...parts)), none = new Uint8Array(32);
    const txs = this.blocks.get(height), n = le(txs.length, 4), split = le(0, 4), science = W.concat(Uint8Array.of(1), le(0, 4));
    const root = H('body', H('split', split), H('science', science), H('txs', n, ...txs.map((t) => H('tx', t.raw))));
    const head = W.concat(le(1, 2), le(height, 8), none, le(1799990000 + height * 30, 8), none, none, root, none, le(0, 8), le(0, 8));
    return { id: W.hex(H('block', head)), block: W.hex(W.concat(head, split, science, n, ...txs.map((t) => t.raw))), confirmations: `${this.height - height + 1}` };
  }

  // The answer to one request, as the object the node would send; null where it has no such page.
  // `blind`: every send reads "unknown". `history` false: a node from before 1.0.6, with no list of an address's blocks.
  answer(url, body) {
    const { pathname: p, searchParams: q } = new URL(url);
    this.asked.push(p);
    if (p === '/api/status') return { chain_id: this.chainId, height: `${this.height}`, time: '1800000000', ready: this.ready };
    if (p === '/api/account') {
      const a = this.account(q.get('addr'));
      return { balance: `${a.balance}`, nonce: `${a.nonce}`, held: [], vesting: [] };
    }
    if (p === '/api/history' && this.history) {
      const mine = [...this.blocks].filter(([, txs]) => txs.some((t) => t.from === q.get('addr') || t.to === q.get('addr')));
      return { ok: true, height: `${this.height}`, heights: mine.map(([h]) => `${h}`).reverse().slice(0, 50) };
    }
    if (p === '/api/block' && this.blocks.has(Number(q.get('height')))) return this.block(Number(q.get('height')));
    if (p === '/api/quote') return { enough: true };   // a node's word: the page must not need it
    if (p === '/api/tx' && body) return { status: this.offer(W.unhex(JSON.parse(body).tx)) };
    if (p === '/api/tx') {
      const id = q.get('id'), h = this.mined.get(id);
      if (this.blind) return { status: 'unknown' };
      if (h) return { status: 'mined', height: `${h}` };
      return { status: this.waiting.has(id) ? 'waiting' : 'unknown' };
    }
    return null;
  }
}
