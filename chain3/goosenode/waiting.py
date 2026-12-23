"""The waiting list (07 §4, brief W-1 to W-8): sends, admin entries and one snapshot.

Every entry is judged by the rules library (`offer.check_tx`) against the tip's state plus the same sender's
entries that already wait. Every signature is checked once: an entry that is judged again after a block is judged
with `sig_checked=True`, per sender, and only for the senders the block touched."""
import hashlib
import heapq

from goose3 import codec
from goose3.block import decode_block
from goose3.state import View

from . import lib
from .lib import BlockError, CodecError

# codes that say the sender did something wrong (they cost points); the others depend on the state, which moves
# (07 §5 "Penalties": a snapshot's signers and signatures depend on the oracle set in the node's state, so they cost nothing)
STATELESS_CODES = {"E_TX_AMOUNT", "E_TX_FEE", "E_TX_ADDR", "E_TX_KEY", "E_TX_SIG", "E_ADMIN_SIG", "E_SNAP_ADDR"}
SEND, ADMIN = "send", "admin"



def snapshot_id(raw):
    """INTERFACE §2: the `id` of a snapshot, which the rules do not define:
    SHA3-256( ASCII("goosecoin|snapshot|") || the snapshot's bytes )."""
    return hashlib.sha3_256(b"goosecoin|snapshot|" + bytes(raw)).digest()

class Entry:
    __slots__ = ("raw", "tx", "kind", "key", "nonce", "fee", "seen", "seq", "digest", "txid")

    def __init__(self, raw, tx, kind, seen, seq):
        self.raw, self.tx, self.kind, self.seen, self.seq = raw, tx, kind, seen, seq
        self.digest = hashlib.sha256(raw).digest()
        if kind == SEND:
            self.key, self.nonce, self.fee = tx.sender, tx.nonce, tx.fee
        else:
            self.key, self.nonce, self.fee = None, tx.n, 0


def kind_of(tx):
    return SEND if tx.type == codec.TX_SEND else ADMIN


class Waiting:
    def __init__(self, core):
        self.core = core
        self.lim = core.limits
        self.by_seq = {}                 # seq -> Entry, sends in the order they were taken
        self.ids = {}                    # digest -> Entry (all kinds)
        self.by_txid = {}                # txid -> Entry (all kinds)
        self.by_sender = {}              # sender -> {nonce: Entry}
        self.admin = []                  # Entry, ascending nonce
        self.heap = []                   # (fee, -seq) of sends, lazily cleaned
        self.heap_seqs = set()
        self.expiry = []                 # (seen + life, seq): each entry goes by its own time (07 §4)
        self.nsend = 0
        self.bytes = 0                   # of sends only: admin entries wait apart from these bounds
        self.seq = 0
        self.snap = None                 # (raw, snapshot, seq)
        self.aside = None                # (raw, snapshot, seq): kept aside, later than the tip (07 §4)

    # ------------------------------------------------------------ reading
    def txs(self):
        """What waits, as bytes: sends in the order they came, then admin entries."""
        return [self.by_seq[q].raw for q in sorted(self.by_seq)] + [e.raw for e in self.admin]

    def snapshot(self):
        return None if self.snap is None else self.snap[0]

    def _in_order(self):
        """For `waiting_ids` (GET /p2p/waiting): admin entries first (by nonce), then sends in the order they came, so
        that a peer can always pull the few entries no fee carries (fix round 2026-12-01)."""
        return list(self.admin) + [self.by_seq[q] for q in sorted(self.by_seq)]

    def ids_in_order(self, limit):
        return [e.txid for e in self._in_order()[:max(0, int(limit))]]

    def by_id(self, txid):
        e = self.by_txid.get(bytes(txid)) if isinstance(txid, (bytes, bytearray, memoryview)) else None
        return None if e is None else e.raw

    def info(self, limit):
        """(txid, type, size, fee, first_seen) of at most `limit` entries, highest fee first. Admin entries pay no fee
        (fee 0): they come after every send, in the order of their nonce."""
        ents = [e for e in self.by_seq.values()]
        top = heapq.nsmallest(max(0, int(limit)), ents, key=lambda e: (-e.fee, e.seq))
        out = top + self.admin[:max(0, int(limit)) - len(top)] if len(top) < limit else top
        return [(e.txid, e.tx.type, len(e.raw), e.fee, e.seen) for e in out]

    def __len__(self):
        return len(self.by_seq) + len(self.admin)

    # ------------------------------------------------------------ structure
    def _add(self, e):
        self.ids[e.digest] = e
        self.by_txid[e.txid] = e
        if e.kind == ADMIN:
            self.admin.append(e)
            self.admin.sort(key=lambda x: x.nonce)
            return
        self.by_seq[e.seq] = e
        # pushed every time: an entry that comes back after a sender's re-judge may have lost its place when
        # the heap was rebuilt meanwhile; a second copy is skipped by tick
        heapq.heappush(self.expiry, (e.seen + self.lim.WAIT_SECONDS, e.seq))
        if len(self.expiry) > 2 * len(self.by_seq) + 1000:
            self.expiry = [(x.seen + self.lim.WAIT_SECONDS, x.seq) for x in self.by_seq.values()]
            heapq.heapify(self.expiry)
        self.nsend += 1
        self.bytes += len(e.raw)
        if e.seq not in self.heap_seqs:
            self.heap_seqs.add(e.seq)
            heapq.heappush(self.heap, (e.fee, -e.seq))
        if len(self.heap) > 2 * self.nsend + 1000:               # stale tuples of removed entries: rebuilt
            self.heap = [(x.fee, -x.seq) for x in self.by_seq.values()]
            heapq.heapify(self.heap)
            self.heap_seqs = {-s for _, s in self.heap}
        self.by_sender.setdefault(e.key, {})[e.nonce] = e

    def _remove(self, e):
        if self.ids.get(e.digest) is not e:
            return
        del self.ids[e.digest]
        self.by_txid.pop(e.txid, None)
        if e.kind == ADMIN:
            self.admin.remove(e)
            return
        del self.by_seq[e.seq]
        self.nsend -= 1
        self.bytes -= len(e.raw)
        d = self.by_sender.get(e.key)
        if d is not None:
            d.pop(e.nonce, None)
            if not d:
                del self.by_sender[e.key]

    def _lowest(self):
        """The send with the lowest fee (the newest of them): the first to go when the list is full."""
        while self.heap:
            fee, nseq = self.heap[0]
            if -nseq in self.by_seq:
                return self.by_seq[-nseq]
            heapq.heappop(self.heap)
            self.heap_seqs.discard(-nseq)
        return None

    def _full(self, size):
        return self.nsend >= self.lim.WAIT_TXS or self.bytes + size > self.lim.WAIT_BYTES

    def _new_entry(self, raw, tx, now):
        self.seq += 1
        e = Entry(raw, tx, kind_of(tx), now, self.seq)
        e.txid = self._txid(tx)                       # kept with the entry: a read call hashes nothing
        return e

    # ------------------------------------------------------------ judging
    def _state(self):
        """(params, the state a view starts from, tip height): S' of 01 §9 when the next block is the first of a version
        with a one-time change (N-O10). `check_snapshot` takes the tip's own state and makes S' itself."""
        t = self.core.tip
        return self.core.params, lib.next_state(self.core.params, t.state, t.height), t.height

    def _view_with(self, entries):
        """The tip's state with `entries` (already checked ones, in order) applied; None if one no longer passes."""
        p, state, h = self._state()
        view = View(state)
        for e in entries:
            try:
                lib.check_tx(p, state, h, e.raw, view=view, sig_checked=True)
            except BlockError:
                return None
        return view

    def _view_below(self, S, nonce):
        """The view of the sender's waiting entries below `nonce` on the tip's state. If one of them no longer passes (the state
        moved in a way the waiting list did not see), the sender is judged again first and what fails is dropped: nothing
        a peer can bring about raises out of here (F-2)."""
        def below():
            return [e for _, e in sorted(self.by_sender.get(S, {}).items()) if e.nonce < nonce]
        view = self._view_with(below())
        if view is None:
            self._rejudge_sender(S, ())
            view = self._view_with(below())
        if view is None:                                     # not to be reached; the offer is judged on the state alone
            view = View(self._state()[1])
        return view

    def _penalty(self, code, snapshot=False):
        if code in STATELESS_CODES:
            return self.lim.PEN_BAD_SNAPSHOT if snapshot else self.lim.PEN_BAD_TX
        return 0

    def _rej(self, e, snapshot=False):
        from .core import Result
        return Result("rejected", e.code, None, self._penalty(e.code, snapshot))

    # ------------------------------------------------------------ offers
    def offer_tx(self, peer, raw, now):
        from .core import Result
        if not isinstance(raw, (bytes, bytearray, memoryview)):
            return Result("malformed", "TYPE", None, self.lim.PEN_MALFORMED)
        raw = bytes(raw)
        p, state, h = self._state()
        if len(raw) > p.MAX_BODY_BYTES:
            return Result("malformed", "TOO_BIG", None, self.lim.PEN_MALFORMED)
        try:
            tx = lib.decode_tx(p, h, raw)
        except CodecError:
            return Result("malformed", "NOT_AN_ENTRY", None, self.lim.PEN_MALFORMED)
        e0 = self.ids.get(hashlib.sha256(raw).digest())
        if e0 is not None:
            return Result("known", None, self._txid(tx))
        kind = kind_of(tx)
        if kind == SEND:
            return self._offer_send(peer, raw, tx, now)
        return self._offer_admin(peer, raw, tx, now)

    def _txid(self, tx):
        return self.core.params.H("txid", tx.core)

    def _offer_send(self, peer, raw, tx, now):
        from .core import Result
        lim, p = self.lim, self.core.params
        _, state, h = self._state()
        S = tx.sender
        mine = self.by_sender.get(S, {})
        old = mine.get(tx.nonce)
        if old is not None:
            if tx.fee <= old.fee:                                # 07 §4: only a higher fee replaces
                return Result("too_cheap", "REPLACE_FEE", self._txid(tx))
        elif len(mine) >= lim.WAIT_PER_SENDER:
            return Result("limited", "SENDER_FULL", self._txid(tx))
        if old is None and self._full(len(raw)):
            low = self._lowest()
            if low is None or tx.fee <= low.fee:                 # before any signature is checked
                return Result("too_cheap", "FULL", self._txid(tx))
        view = self._view_below(S, tx.nonce)
        try:
            lib.check_tx(p, state, h, raw, view=view)
        except BlockError as e:
            return self._rej(e)
        # the sender's later entries are judged again on top of it (W-3), without a signature check
        later, keep = [e for _, e in sorted(mine.items()) if e.nonce > tx.nonce], []
        dropped = []
        for i, e in enumerate(later):
            try:
                lib.check_tx(p, state, h, e.raw, view=view, sig_checked=True)
                keep.append(e)
            except BlockError:
                dropped = later[i:]
                break
        entry = self._new_entry(raw, tx, now)
        remove = ([old] if old is not None else []) + dropped
        evict = self._plan_evictions(entry, remove, keep)
        if evict is None:
            return Result("too_cheap", "FULL", self._txid(tx))
        for e in remove + evict:
            self._remove(e)
        self._add(entry)
        return Result("accepted", None, self._txid(tx), relay=True)

    def _plan_evictions(self, entry, removed, keep):
        """The entries that go to make room for `entry` (07 §4: the lowest fee first, with it the same sender's later
        entries), or None if the newcomer does not get in: its fee must be higher than every one that leaves."""
        freed = len(removed)
        freed_bytes = sum(len(e.raw) for e in removed)
        gone = set(id(e) for e in removed)
        out, popped = [], []
        ok = True
        while (self.nsend - freed + 1 > self.lim.WAIT_TXS) or (self.bytes - freed_bytes + len(entry.raw) > self.lim.WAIT_BYTES):
            low = self._lowest_not(gone, popped)
            if low is None or low.fee >= entry.fee:
                ok = False
                break
            victims = [low]
            victims += [e for n, e in sorted(self.by_sender[low.key].items()) if n > low.nonce and id(e) not in gone]
            if low.key == entry.key and low.nonce < entry.nonce:
                ok = False                                      # the newcomer would no longer continue the sequence
                break
            for v in victims:
                if id(v) not in gone:
                    gone.add(id(v))
                    out.append(v)
                    freed += 1
                    freed_bytes += len(v.raw)
        for item in popped:
            heapq.heappush(self.heap, item)
        return out if ok else None

    def _lowest_not(self, gone, popped):
        while self.heap:
            fee, nseq = self.heap[0]
            e = self.by_seq.get(-nseq)
            if e is None:
                heapq.heappop(self.heap)
                self.heap_seqs.discard(-nseq)
                continue
            if id(e) in gone:
                popped.append(heapq.heappop(self.heap))
                continue
            popped.append(heapq.heappop(self.heap))
            return e
        return None

    # -- admin entries (the oracle set is the only one)
    def _offer_admin(self, peer, raw, tx, now):
        from .core import Result
        p, state, h = self._state()
        if len(self.admin) >= self.lim.WAIT_ADMIN:
            return Result("limited", "ADMIN_FULL", self._txid(tx))
        view = self._view_with(self.admin)
        if view is None:
            self._rejudge_admin(())
            view = self._view_with(self.admin)
            if view is None:
                view = View(state)
        try:
            lib.check_tx(p, state, h, raw, view=view)
        except BlockError as e:
            return self._rej(e)
        self._add(self._new_entry(raw, tx, now))
        return Result("accepted", None, self._txid(tx), relay=True)

    # -- the snapshot (07 §4, W-7)
    def offer_snapshot(self, peer, raw, now):
        """The Result carries the snapshot's `id` (INTERFACE §2, `snapshot_id`) whenever the bytes are bytes."""
        res = self._offer_snapshot(peer, raw, now)
        if res.id is None and isinstance(raw, (bytes, bytearray, memoryview)):
            res.id = snapshot_id(raw)
        return res

    def _offer_snapshot(self, peer, raw, now):
        from .core import Result
        core = self.core
        p, state, h = self._state()
        if not isinstance(raw, (bytes, bytearray, memoryview)):
            return Result("malformed", "TYPE", None, self.lim.PEN_MALFORMED)
        raw = bytes(raw)
        if len(raw) > p.MAX_BODY_BYTES:
            return Result("malformed", "TOO_BIG", None, self.lim.PEN_MALFORMED)
        if (self.snap is not None and self.snap[0] == raw) or (self.aside is not None and self.aside[0] == raw):
            return Result("known")
        early = False
        try:
            snap = lib.check_snapshot(p, core.tip.state, h, core.tip.time, raw)
        except CodecError:
            return Result("malformed", "NOT_AN_ENTRY", None, self.lim.PEN_MALFORMED)
        except BlockError as e:
            if e.code == "E_SNAP_TIME" and self._passes(raw, now):
                snap, early = lib.decode_snapshot(p, h, raw), True       # later than the tip, not later than the clock
            else:
                return Result("rejected", e.code, None, self._penalty(e.code, True))
        self.seq += 1
        slot = (raw, snap, self.seq)
        if early:
            if self.aside is not None and self._rank(slot) <= self._rank(self.aside):
                return Result("dropped", "NOT_BEST")
            self.aside = slot
            return Result("early", None, None, relay=False)
        if self.snap is not None and self._rank(slot) <= self._rank(self.snap):
            return Result("dropped", "NOT_BEST")                  # equal: the first seen stays
        self.snap = slot
        return Result("accepted", None, None, relay=True)

    # ------------------------------------------------------------ after a new tip (W-8, B-5) and time
    def on_new_tip(self, old, path, rolled, now=None):
        """`path`: the records of the blocks that are now the best chain above the fork, `rolled`: the ids of the blocks of
        the best chain that were given up (empty for a plain extension)."""
        core = self.core
        p = core.params
        touched, admin_in = set(), False
        in_new = set()
        for rec in path:
            _, body = decode_block(p, rec.raw + core.store.body(rec.id))
            for tx in body.txs:
                in_new.add(tx.encode())
                if tx.type == codec.TX_SEND:
                    touched.add(tx.sender)
                else:
                    admin_in = True
        if rolled:
            extra = []
            for bid in rolled:
                rec = core.tree.get(bid)
                _, body = decode_block(p, rec.raw + core.store.body(bid))
                for tx in body.txs:
                    if tx.encode() not in in_new:
                        extra.append(tx)
            self._rejudge_all(extra, core.tip.time if now is None else now)
        elif p.state_change_at(old.height + 1) is not None or p.state_change_at(core.tip.height + 1) is not None:
            # a one-time change of 01 §9 stood or stands between the state the entries were judged against and the one
            # the next block reads: anything may have changed, so everything is judged again (07 §4, never a fault)
            self._rejudge_all([], core.tip.time if now is None else now)
        else:
            for S in touched:
                self._rejudge_sender(S, (), in_new)
            if admin_in:
                self._rejudge_admin(())
        self._judge_snapshot(now)

    def _rejudge_sender(self, S, extra, gone=frozenset()):
        mine = list(self.by_sender.get(S, {}).values())
        for e in mine:
            self._remove(e)
        cands = {}
        for e in sorted(mine, key=lambda x: x.seq):
            if e.raw not in gone:                    # an entry the block holds is simply gone (W-8)
                cands.setdefault(e.nonce, e)
        for e in extra:
            cur = cands.get(e.nonce)
            if cur is None or e.fee > cur.fee:
                cands[e.nonce] = e
        p, state, h = self._state()
        view = View(state)
        for n in sorted(cands):
            e = cands[n]
            try:
                lib.check_tx(p, state, h, e.raw, view=view, sig_checked=True)
            except BlockError:
                continue
            if len(self.by_sender.get(S, {})) < self.lim.WAIT_PER_SENDER:
                self._add(e)

    def _rejudge_admin(self, extra):
        cands = {e.nonce: e for e in self.admin}
        for e in list(self.admin):
            self._remove(e)
        for e in extra:
            cands.setdefault(e.nonce, e)
        p, state, h = self._state()
        view = View(state)
        for n in sorted(cands):
            try:
                lib.check_tx(p, state, h, cands[n].raw, view=view, sig_checked=True)
            except BlockError:
                continue
            if len(self.admin) < self.lim.WAIT_ADMIN:
                self._add(cands[n])

    def _rejudge_all(self, txs, now):
        """After a switch (07 §4, brief B-5): the entries of the blocks given up come back, their signatures counted as
        checked, they count as taken at `now` (the moment of the switch), everything is judged again on the new state and the
        bounds hold (F-5)."""
        extra = {}
        for tx in txs:
            e = self._new_entry(tx.encode(), tx, now)
            extra.setdefault((e.kind, e.key), []).append(e)
        senders = list(dict.fromkeys(list(self.by_sender) + [k for (kd, k) in extra if kd == SEND]))   # an order that does not depend on hashing
        for S in senders:
            self._rejudge_sender(S, extra.get((SEND, S), ()))
        self._rejudge_admin(extra.get((ADMIN, None), ()))
        self._enforce_bounds()

    def _enforce_bounds(self):
        """Where the bounds for sends are passed, the lowest fee leaves first (of equal fees the one taken last), with it the
        same sender's later nonces, as in a full list."""
        while self.nsend > self.lim.WAIT_TXS or self.bytes > self.lim.WAIT_BYTES:
            low = self._lowest()
            if low is None:
                return
            for n, e in sorted(self.by_sender.get(low.key, {}).items()):
                if n >= low.nonce:
                    self._remove(e)

    @staticmethod
    def _rank(slot):
        """Latest export_time, then highest base_height, then the one seen first (a smaller seq)."""
        return (slot[1].export_time, slot[1].base_height, -slot[2])

    def _judge_snapshot(self, now=None):
        """After every new tip (07 §4): the waiting snapshot is judged again and dropped if it no longer passes; the one kept
        aside waits if it passes and ranks before it, stays if it fails only for its time, else it is dropped."""
        core = self.core
        p, state, h = self._state()
        if self.snap is not None:
            try:
                lib.check_snapshot(p, core.tip.state, h, core.tip.time, self.snap[0])
            except (BlockError, CodecError):
                self.snap = None
        if self.aside is None:
            return
        raw = self.aside[0]
        try:
            lib.check_snapshot(p, core.tip.state, h, core.tip.time, raw)
        except CodecError:
            self.aside = None
            return
        except BlockError as e:
            if e.code == "E_SNAP_TIME" and now is not None and self._passes(raw, now):
                return                                          # still only early
            self.aside = None
            return
        slot, self.aside = self.aside, None
        if self.snap is None or self._rank(slot) > self._rank(self.snap):
            self.snap = slot
            core._ev("snapshot", id=snapshot_id(raw))

    def _passes(self, raw, time):
        core = self.core
        try:
            lib.check_snapshot(core.params, core.tip.state, core.tip.height, time, raw)
            return True
        except (BlockError, CodecError):
            return False

    def tick(self, now):
        """07 §4: sends are dropped 24 hours after the node took them, each by its own time (admin entries do not
        expire, 07 §7); a sender's later nonces go with a send that expired, since they no longer continue the sequence."""
        life = self.lim.WAIT_SECONDS
        while self.expiry and self.expiry[0][0] <= now:
            _, seq = heapq.heappop(self.expiry)
            e = self.by_seq.get(seq)
            if e is None or e.seen + life > now:
                continue
            self._remove(e)
            for n, later in sorted(self.by_sender.get(e.key, {}).items()):
                if n > e.nonce:
                    self._remove(later)
