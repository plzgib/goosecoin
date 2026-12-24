// Blocks for a made-up node, as /api/block gives them: their bytes, and a header that names what is in them.
import * as C from '../src/core.js';

const A = (n) => new Uint8Array(32).fill(n);
/** For one network: make(height, sends, named, target), a send being [from, to, amount] with an address of 32 equal bytes as its byte. */
export function blockMaker(net) {
  const u32 = (n) => new Uint8Array(new Uint32Array([n]).buffer), u64 = (n) => new Uint8Array(new BigUint64Array([BigInt(n)]).buffer);
  const H = (tag, ...b) => C.taggedHash(net, tag, C.concat(...b));
  // a block at `height` with these sends [from, to, amount] and a split of two members; `named`: the sends its header names
  return (height, sends, named = sends, target = A(255)) => {
    const raws = (l) => l.map(([f, t, amount]) => C.concat([1], A(f), A(t), u64(amount), u64(1000000), u64(1), new Uint8Array(2420)));
    const split = C.concat(u32(2), A(5), u32(3), A(6), u32(1)), science = C.concat([1], u32(0));
    const root = H('body', H('split', split), H('science', science), H('txs', u32(named.length), ...raws(named).map((r) => H('tx', r))));
    const head = C.concat([1, 0], u64(height), A(0), u64(1700000000 + height), target, A(9), root, A(0), u64(0), u64(0));
    return { id: C.hex(H('block', head)), block: C.hex(C.concat(head, split, science, u32(sends.length), ...raws(sends))), confirmations: '2' };
  };
}
