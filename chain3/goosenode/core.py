"""Core: the node around the rules library (07).

ENTRY POINTS (the signatures that the network, wallet and pool parts are written against):

  Core(params, data_dir, *, first_state=None, checkpoints=(), min_work=0, limits=None);  close()
  offer_headers(peer, [header bytes], now) offer_block(peer, bytes, now) offer_body(peer, block_id, body, now)
  offer_tx(peer, tx_bytes, now)            offer_snapshot(peer, bytes, now)          each returns a Result
  next_target(parent_id) -> int or None    knows(addr) -> bool
  tick(now) -> [Event]                     clock_warning(now)                        wanted(now) -> [(id, [peers])]
  peer_connected(peer, outgoing, now)      peer_gone(peer)    peer_clock(peer, their_clock, now)
  asked(peer, block_id, now)               ask_failed(peer, block_id, now)          clear_alarm(kind=None)
  reading: tip (Tip: id, height, time, work, header, state), ready(now), status(id), header(id), block(id),
           id_at(height), headers_from(height, count), blocks_from(height, max_bytes), waiting_txs(),
           waiting_snapshot(), alarms()
  locate(ids) -> (id, height) | None;  waiting_ids(limit=6008), waiting_tx(txid) -> bytes | None,
           waiting_info(limit=500) -> [(txid, type, size, fee, first_seen)]
  template(miner, split, now, extranonce=0) -> Template, a pair (header bytes of 186 without the nonce, body bytes);
           `.code` / `.error` say why there is none (a refused split) and then both are None It stores, chooses a chain, holds what waits and builds
templates. It decides nothing about validity: every verdict comes from `goose3` through `lib.py`.

One thread at a time. No sockets, no threads, no clock of its own: time enters as `now`, whole seconds.
No call raises for anything a peer or a wallet can send; a fault of the node itself raises NodeFault and
leaves the store as it was before the call.

COST of the read calls (none grows with the height of the chain; none hashes or checks a signature):
  tip, ready, status, header, block, id_at   one lookup (the header cache, else one row of the store); block reads one body
  headers_from, blocks_from                  at most `count` (3,000) or 4,096 rows of the store
  locate(ids)                                at most 64 lookups of one row each; None for more than 64 or a bad id
  waiting_tx(txid)                           one dictionary lookup; the txid is kept with the entry
  waiting_ids(limit), waiting_txs()          sorting the waiting list by arrival: O(n log n), n at most 5,000 + 8;
                                             waiting_ids lists admin entries, then sends
  waiting_info(limit)                        a selection of the `limit` highest fees: O(n log limit), n at most 5,000; entries
                                             with no fee (admin entries, by nonce) come after every send
  LIB-Q1 is closed: a block whose header the node holds as passed is applied with `pow_checked=True`, so its proof of work is
  computed once (07 §5 "Verdicts are remembered").

STATUSES, each with the sentence of 07 or 02 it stands for (`Result.status`):

  accepted        the thing is new and was taken: a header stored (07 §5), a block made fully valid (02 §1,
                  "valid"), an entry put on a waiting list (07 §4)
  known           already known: nothing was done and nobody is penalised
  unknown_parent  02 §2: the parent is not known; the header waits in a bounded list (07 §5) and `want`
                  names the parent
  pending_parent  02 §2: the header passed 02 §2 and §3 but the parent is not fully checked, so 02 §6 and
                  §7 wait; checks 2.1 to 5.7 have run (brief V-8)
  waiting_epoch   reserved, never returned since 07 §2 ("Side branches"): a header on a stored block that is not the tip
                  is a sequence of one and its proof of work is computed at once (07 §5 "RandomX keys")
  held            07 §1: a block more than FUTURE_LIMIT ahead of the clock is kept aside and connected
                  when the clock has caught up; never invalid, never a penalty
  hold_full       07 §1: the hold list is full and this block is the one furthest ahead; it is dropped
  too_far         07 §1: a block more than 2 hours ahead is not kept at all
  dropped         07 §2 "Side branches": the sequence does not have more chain work than the tip; nothing
                  stored, no proof of work computed, nobody penalised
  refused_deep    07 §2 "The reorg limit": the fork is where the limit refuses the other chain; an alarm is
                  raised, the node keeps its chain, no proof of work was computed
  checkpoint      07 §2: a header at a checkpoint height with another id, or built on one; no proof of work
  invalid_header  02 §1: fails 02 §2 or §3 (`code`); not stored (E_POW is remembered in a bounded list)
  wrong_body      02 §1 and §4: these bytes are not the body of that header; the body is dropped, nothing is
                  remembered about the block
  invalid_block   02 §1 and §5 to §7: the header and the body it commits to break a rule; remembered for good
  invalid_known   a block already remembered as invalid (`code`); built on one is E_PARENT
  not_a_block     02 §2.1 E_SIZE: shorter than a header; no id, nothing to remember
  malformed       not the kind of thing a peer may send (wrong type, more than MAX_HEADERS_PER_OFFER, ...)
  unknown_header  a body was offered for a header the node does not know
  rejected        a transaction or snapshot that fails 02 §9 (`code`)
  replaced        (reserved: a replacement is answered `accepted`, 07 §4: same sender and nonce, a higher fee)
  too_cheap       07 §4: the waiting list is full and this fee does not beat the lowest, or a replacement that pays no more
  early           07 §4 "kept aside": a snapshot later than the tip's time but not than `now`; no points, not relayed
  limited         07 §4: a bound was met (per sender)
  busy            the call was refused for a reason that is not the input's (reserved)
  error           a bug of the node caught at the border of a call (also raised as an alarm)
"""
import logging
from collections import OrderedDict
from dataclasses import dataclass

from goose3 import statefile
from goose3.errors import BlockError, INVALID_HEADER, NodeFault, PendingParent, StateFileError, WRONG_BODY

from . import lib, store as st
from .side import SideSet
from .hold import Held, Orphans
from .limits import Limits
from .states import States
from .tree import Tree

log = logging.getLogger("goosenode")

STATUSES = ("accepted", "known", "unknown_parent", "pending_parent", "waiting_epoch", "held", "hold_full",
            "too_far", "dropped", "refused_deep", "checkpoint", "invalid_header", "wrong_body", "invalid_block",
            "invalid_known", "not_a_block", "malformed", "unknown_header", "rejected", "replaced", "too_cheap", "early",
            "limited", "busy", "error")


class Event:
    __slots__ = ("kind", "data")

    def __init__(self, kind, **data):
        self.kind, self.data = kind, data

    def to_dict(self):
        d = {"kind": self.kind}
        for k, v in sorted(self.data.items()):
            d[k] = v.hex() if isinstance(v, (bytes, bytearray)) else v
        return d

    def __repr__(self):
        return f"Event({self.kind}, {self.data})"


class Result:
    __slots__ = ("status", "code", "id", "penalty", "relay", "events", "items", "want")

    def __init__(self, status, code=None, id=None, penalty=0, relay=False, want=()):
        self.status, self.code, self.id, self.penalty, self.relay = status, code, id, penalty, relay
        self.events, self.items, self.want = [], [], list(want)

    def to_dict(self):
        d = {"status": self.status, "code": self.code, "id": None if self.id is None else self.id.hex(),
             "penalty": self.penalty, "relay": self.relay, "events": [e.to_dict() for e in self.events]}
        if self.want:
            d["want"] = [w.hex() for w in self.want]
        if self.items:
            d["items"] = [i.to_dict() for i in self.items]
        return d

    def __repr__(self):
        return f"Result({self.status}, {self.code}, penalty={self.penalty}, relay={self.relay})"


@dataclass(frozen=True)
class Tip:
    """One immutable value, replaced as a whole, never edited: safe to read from another thread."""
    id: bytes
    height: int
    time: int
    work: int
    header: bytes
    state: object


class Peer:
    """`asked`: block id -> [retry_at, fails] for the bodies this peer was asked for on this connection. `retry_at` is
    None while the ask is open, else the time from which the peer may be asked for that body again (07 §5)."""
    __slots__ = ("outgoing", "since", "clock", "asked")

    def __init__(self, outgoing, since):
        self.outgoing, self.since, self.clock, self.asked = outgoing, since, None, {}


def _bytes_like(x):
    return isinstance(x, (bytes, bytearray, memoryview))


class Core:
    def __init__(self, params, data_dir, *, first_state=None, checkpoints=(), min_work=0, limits=None):
        self.params = params
        self.limits = limits or Limits()
        self.min_work = int(min_work)
        self.checkpoints = {int(h): bytes(i) for h, i in checkpoints}
        self.debug = False                     # tests: let a bug raise instead of being caught at the border
        self.g0 = params.GENESIS_HEIGHT
        self._events = []
        self._alarms = []
        self.peers = {}
        self.orphans = Orphans(self.limits.ORPHANS_PER_PEER, self.limits.ORPHANS_TOTAL)
        self.held = Held(self.limits.HOLD_MAX)
        self.bad = OrderedDict()               # remembered bad headers: id -> (code, kind)   (V-4)
        self.far_seen = OrderedDict()          # ids seen more than FUTURE_KEEP ahead (bounded)
        self.missing = OrderedDict()           # id -> {"seen", "out": {peer: time}, "from": {peer: None} in the order they offered the header}
        self._clock_warned = False
        self._release_queue = []
        self._resume = []
        self.waiting = None
        self.side = SideSet()
        self._fresh = set()                    # headers stored by the call that runs now: never trimmed by it (07 §2)
        self._version_work = 0                 # chain work of the best chain of newer-version headers seen (07 §5)
        self._version_seen = OrderedDict()     # ids of newer-version headers whose proof of work passed (bounded)
        first = self._first_state(first_state)
        self.store = st.Store(data_dir, params.CHAIN_ID, params.PARAMS_HASH)
        try:
            self.tree = Tree(self.store, params)
            self.states = States(params, self.store, self.tree, self.limits, first)
            self._open(first)
        except BaseException:
            self.store.close()
            raise
        from .waiting import Waiting
        self.waiting = Waiting(self)

    # ------------------------------------------------------------ start (S-1, S-4, S-6)
    def _first_state(self, first_state):
        p = self.params
        if first_state is None:
            return p.genesis_state()
        if isinstance(first_state, (bytes, bytearray)):
            try:
                state, h = statefile.read_state(p, bytes(first_state))
                if h != p.GENESIS_HEIGHT:
                    raise StateFileError(6, "the height of the first state is not GENESIS_HEIGHT")
                statefile.check_first_state(p, state)
            except StateFileError as e:
                raise NodeFault(f"the first state is refused: {e}") from None
        else:
            state = first_state
        from goose3.state import state_root_naive
        if state_root_naive(p, state) != p.genesis_header[146:178]:
            raise NodeFault("the first state does not have the root of the first block")
        return state

    def _open(self, first):
        p, store = self.params, self.store
        if store.header(p.CHAIN_ID) is None:
            with store.tx():
                store.insert_header(p.CHAIN_ID, self.g0, bytes(32), p.genesis_header, 0, st.VALID, 0)
                store.set_best(self.g0 - 1, [p.CHAIN_ID])
                store.set_meta("max_unit", self._unit(p.START_TARGET).to_bytes(33, "big"))
        self.max_unit = int.from_bytes(store.meta("max_unit"), "big")
        self._checkpoints_at_start()
        self._load_side()
        self.states.load_listed()
        store.sweep_unlisted_files()
        h, bid = store.best_tip()
        rec = self.tree.get(bid)
        if rec is None or not store.has_body(bid) and rec.height > self.g0:
            raise NodeFault("the tip has no body in the store")
        # S-6: the newest listed state file on the best chain, then the blocks after it
        base_rec, base = None, None
        for fid, fh, name in sorted(((i, hh, n) for i, (hh, n) in self.states.files.items()), key=lambda x: -x[1]):
            fr = self.tree.get(fid)
            if fr is None or fr.height > rec.height or not self.tree.on_best(fr):
                continue
            s = self.states._load_file(fr)
            if s is not None:
                base_rec, base = fr, s
                break
        if base is None:
            base_rec, base = self.tree.get(p.CHAIN_ID), first
        chain = []
        cur = rec
        while cur.id != base_rec.id:
            chain.append(cur)
            cur = self.tree.get(cur.parent)
        view = self.tree.view_of(base_rec)
        state = base
        self.states.window[base_rec.id] = base
        for r in reversed(chain):
            state, view = self.states.apply(state, view, r)
            self.states.set_tip(r, state)
        while len(self.states.window) > self.limits.KEEP_STATES + 1:
            self.states.window.popitem(last=False)
        self.states.window[rec.id] = state
        self.tip = Tip(rec.id, rec.height, rec.time, rec.work, rec.raw, state)
        for row in store.headers_with_status(st.HEADER):
            r = self.tree.get(bytes(row[0]))
            if store.has_body(r.id):
                self._resume.append(r.id)
            else:
                self.missing[r.id] = {"seen": r.seen, "out": {}, "from": {}}
        self._prune_files()

    def _checkpoints_at_start(self):
        """07 §2, checkpoint bullet: a stored best chain that has another id at a checkpoint height gives up its blocks
        from the lowest such height on. They and what builds on them are deleted from the store (headers, bodies and
        state files), and the block at the checkpoint height is remembered as refused in memory only, as a header
        refused at run time is (`bad`, kind "checkpoint": offered again it is answered `checkpoint`, no points, and so
        is a header built on it). Nothing of the verdict is stored, so a restart with other checkpoints judges those
        blocks afresh (fix round of 2026-12-01). The best chain ends at the block below, and an alarm of kind
        `checkpoint` (key: the height) says so. The state is replayed from the newest state file below that point, or
        from the first state when none is (the alarm says which)."""
        store = self.store
        old = [bytes(r[0]) for r in store.q("SELECT id FROM headers WHERE status=? AND code=?",
                                            (st.INVALID, "CHECKPOINT")).fetchall()]
        if old:                                 # verdicts an earlier version stored: judged afresh
            with store.tx(full=False):
                for b in old:
                    store.delete_header(b)
            for b in old:
                self.tree.drop(b)
        for h in sorted(self.checkpoints):
            if h <= self.g0:
                continue
            have = store.best_id(h)
            if have is None or have == self.checkpoints[h]:
                continue
            below = h - 1
            todo, ids, seen = [bytes(have)], [], {bytes(have)}
            while todo:
                b = todo.pop()
                ids.append(b)
                for c in store.children(b):
                    cid = bytes(c[0])
                    if cid not in seen:
                        seen.add(cid)
                        todo.append(cid)
            with store.tx(full=False):
                for b in ids:
                    store.delete_header(b)
                    store.drop_statefile(b)
                store.set_best(below, [])
            for b in ids:
                self.tree.drop(b)
            self._remember_bad(bytes(have), "CHECKPOINT", "checkpoint")
            if below <= self.g0:
                where = "the node starts again from its first state"
            else:
                where = f"the node's best chain now ends at height {below}"
            self._alarm("checkpoint", f"the stored best chain has another block than the checkpoint at height {h}; "
                                      f"its blocks from there on are given up; {where}", key=h)
            return

    def close(self):
        self.store.close()

    @staticmethod
    def _unit(target_int):
        from goose3.pow import work_of_target
        return work_of_target(target_int)

    # ------------------------------------------------------------ helpers
    def _ev(self, kind, **data):
        e = Event(kind, **data)
        self._events.append(e)
        return e

    def _finish(self, res):
        res.events, self._events = self._events, []
        self._fresh = set()
        return res

    def _res(self, status, code=None, id=None, relay=False, want=(), penalty=None):
        lim = self.limits
        if penalty is None:
            penalty = {"not_a_block": lim.PEN_NOT_A_BLOCK, "malformed": lim.PEN_MALFORMED,
                       "wrong_body": lim.PEN_WRONG_BODY, "invalid_block": lim.PEN_INVALID_BLOCK,
                       "invalid_header": 0 if code in ("E_PARENT", "E_VERSION") else lim.PEN_INVALID_HEADER}.get(status, 0)
        return Result(status, code, id, penalty, relay, want)

    def _alarm(self, kind, text, **data):
        for a in self._alarms:
            if a["kind"] == kind and a.get("key") == data.get("key"):
                return
        self._alarms.append({"kind": kind, "text": text, **data})
        del self._alarms[:-self.limits.ALARMS]
        self._ev("alarm", alarm=kind, key=data.get("key"), text=text)

    def alarms(self):
        return [dict(a) for a in self._alarms]

    def clear_alarm(self, kind=None):
        """The operator has looked. A version alarm comes back with the next newer-version headers that are ahead."""
        self._alarms = [a for a in self._alarms if kind is not None and a["kind"] != kind]
        if kind in (None, "version"):
            self._version_work = 0

    @property
    def catching_up(self):
        """07 §2: the tip's chain work is below `min_work`, or checkpoints were given and the tip is below the highest."""
        return self.tip.work < self.min_work or (bool(self.checkpoints) and self.tip.height < max(self.checkpoints))

    def ready(self, now=None):
        """07 §2 and §5: the node may build blocks and call itself in step. False while catching up (the chain
        work of the tip is below `min_work`, brief B-7) and while the version alarm blocks (B-9, `version_state`)."""
        return not self.catching_up and self.version_state() != "blocking"

    def not_yet(self, now):
        """07 §3 (node policy, not a chain rule): at height 0 the tip is the genesis block and the clock has not reached
        the genesis time, so a block built now would carry a time later than the clock. A block producer hands out no
        work while this is true; `template` itself is not changed. Above height 0 a tip a little ahead of the clock is
        valid (FUTURE_LIMIT) and work goes on, so no one can make honest miners wait by stamping a block ahead."""
        return self.tip.height == 0 and now < self.tip.time

    def version_state(self):
        """07 §5 "Versions" (fix round of 2026-12-01): None while no chain of headers that fail only 02 §2.5 has more
        work than the tip; "listed" (the alarm stands, the node still builds) while one has more work, but not more
        than VERSION_LEAD blocks of the tip's work more; "blocking" beyond that: the network has moved on."""
        tip = self.tip
        if self._version_work <= tip.work:
            return None
        lead = self.limits.VERSION_LEAD * self._unit(int.from_bytes(tip.header[50:82], "big"))
        return "blocking" if self._version_work > tip.work + lead else "listed"

    def _version_update(self):
        """Raise, update or take away the alarm `version` after the version work or the tip changed."""
        state = self.version_state()
        al = next((a for a in self._alarms if a["kind"] == "version"), None)
        if state is None:
            self._version_work = 0
            if al is not None:
                self._alarms.remove(al)
                self._ev("alarm_cleared", alarm="version", key="version",
                         text="no chain of newer-version headers has more work than the tip any more")
            return
        text = ("headers that fail only the version check have more work than the tip; the software is probably "
                "out of date" + ("; the node builds no blocks" if state == "blocking" else
                                 "; the node still builds blocks while that chain is at most "
                                 f"{self.limits.VERSION_LEAD} blocks ahead"))
        if al is None:
            self._alarm("version", text, key="version", blocking=state == "blocking")
        elif al.get("blocking") != (state == "blocking"):
            al["blocking"], al["text"] = state == "blocking", text
            self._ev("alarm", alarm="version", key="version", text=text)

    def _guard(self, fn, *args):
        """The border of a call: nothing a peer sends may raise out of it."""
        try:
            return fn(*args)
        except NodeFault:
            self._events = []
            self._fresh = set()
            raise
        except Exception as e:
            self._fresh = set()
            if self.debug:
                raise
            self._events = []
            log.exception("a bug of the node, caught at the border of a call")
            self._alarm("internal", f"{type(e).__name__}: {e}", key=type(e).__name__)
            return self._finish(Result("error", "INTERNAL"))

    # ------------------------------------------------------------ remembered bad headers (V-4)
    def _remember_bad(self, bid, code, kind):
        self.bad[bid] = (code, kind)
        self.bad.move_to_end(bid)
        while len(self.bad) > self.limits.BAD_HEADERS:
            self.bad.popitem(last=False)

    # ------------------------------------------------------------ offer_headers
    def offer_headers(self, peer, headers, now):
        return self._guard(self._offer_headers, peer, headers, now)

    def _offer_headers(self, peer, headers, now):
        self._resume_pending(now)
        if not isinstance(headers, (list, tuple)) or any(not _bytes_like(h) for h in headers[:self.limits.MAX_HEADERS_PER_OFFER + 1]):
            return self._finish(self._res("malformed", "TYPE"))
        if len(headers) > self.limits.MAX_HEADERS_PER_OFFER:
            return self._finish(self._res("malformed", "TOO_MANY"))
        out = Result("known")
        hbs = [bytes(h) for h in headers]
        i, accepted = 0, False
        while i < len(hbs):
            used, item = self._header_run(peer, hbs, i, now)
            out.items.append(item)
            i += used
            if item.status == "accepted":
                accepted = True
                out.relay = out.relay or item.relay
            elif item.status != "known":
                out.penalty += item.penalty
                break
        fails = [it for it in out.items if it.status not in ("accepted", "known")]
        if fails:
            out.status, out.code, out.id, out.want = fails[0].status, fails[0].code, fails[0].id, fails[0].want
        elif accepted:
            out.status = "accepted"
        if out.items:
            out.id = out.items[-1].id if not fails else out.id
        self._after_headers(now)
        return self._finish(out)

    def _after_headers(self, now):
        self._drain_releases(now)

    def _pre(self, hb):
        """Length, decoding and 02 §2.1 to §2.3. Returns (hdr, id, None) or (None, None, Result)."""
        if len(hb) < 194:
            return None, None, self._res("not_a_block", "E_SIZE")
        if len(hb) > 194:
            return None, None, self._res("malformed", "HEADER_SIZE")
        try:
            hdr, bid = lib.check_unparented(self.params, hb)
        except BlockError as e:
            return None, None, self._res("invalid_header", e.code)
        return hdr, bid, None

    def _load_side(self):
        """At start: every stored block that is not on the best chain and not invalid (one scan, as the start may)."""
        rows = self.store.q("SELECT h.id, h.parent, h.work, LENGTH(h.raw) + COALESCE(LENGTH(b.body), 0) FROM headers h "
                            "LEFT JOIN best ON best.id = h.id LEFT JOIN bodies b ON b.id = h.id "
                            "WHERE best.id IS NULL AND h.status != ? ORDER BY h.seq", (st.INVALID,)).fetchall()
        for bid, parent, work, size in rows:
            self.side.add(bytes(bid), bytes(parent), st.work_from_bytes(work), size)

    def _trim_side(self):
        """07 §2: over the bound, the leaf with the least chain work goes first. Two exceptions (fix round of
        2026-12-01): the blocks of the kept chain with the most work, where it is ahead of the tip (the node's way
        forward while its bodies come), do not count against SIDE_BLOCKS (their bytes count against SIDE_BYTES), and
        a header stored by the call that runs now is never removed by it (`_fresh`)."""
        lim, side = self.limits, self.side
        if not side.over(lim.SIDE_BLOCKS, lim.SIDE_BYTES):
            return
        ahead = self._ahead_chain()
        while True:
            over_bytes = side.size > lim.SIDE_BYTES
            if not over_bytes and len(side) - len(ahead) <= lim.SIDE_BLOCKS:
                return
            leaf = side.weakest_leaf(self._fresh if over_bytes else self._fresh | ahead)
            if leaf is None:
                return
            self._ev("side_trimmed", id=leaf)
            self._forget(leaf)
            if leaf in ahead:
                ahead = {a for a in ahead if a in side.items}

    def _ahead_chain(self):
        """The kept blocks (headers or blocks not on the node's chain) of the chain with the most work, if that is more
        than the tip's: the chain the node is fetching bodies for."""
        top = self.side.heaviest()
        if top is None or self.side.work(top) <= self.tip.work:
            return set()
        return self.side.chain_down(top)

    def _is_leaf_extension(self, parent):
        """07 §2, B-2: only a header that builds on the tip is taken alone. One that builds on any other stored block is a
        sequence of one (`_fork_run`): the reorg limit and the work gate come before its proof of work (F-1)."""
        return parent.id == self.tip.id

    def _header_run(self, peer, hbs, i, now):
        """Takes the header at hbs[i], or the whole sequence that starts there. Returns (used, Result)."""
        hb = hbs[i]
        hdr, bid, err = self._pre(hb)
        if err is not None:
            return 1, err
        rec = self.tree.get(bid)
        if rec is not None:
            if rec.status == st.INVALID:
                if rec.code == "CHECKPOINT":
                    return 1, self._res("checkpoint", "CHECKPOINT", bid)
                return 1, self._res("invalid_known", rec.code, bid)
            self._note_offer(rec, peer)
            return 1, Result("known", None, bid)
        bad = self.bad.get(bid)
        if bad is not None:
            if bad[1] == "version" and i + 1 < len(hbs):
                parent = self.tree.get(hdr.prev)                 # a newer-version chain that may have grown since
                if parent is not None and parent.status != st.INVALID:
                    self._version_probe(parent, hbs[i:], self.tree.view_of(parent))
            return 1, self._res("checkpoint" if bad[1] == "checkpoint" else "invalid_header", bad[0], bid,
                                penalty=0 if bad[1] == "checkpoint" else None)
        cp = self.checkpoints.get(hdr.height)
        if cp is not None and cp != bid:
            self._remember_bad(bid, "CHECKPOINT", "checkpoint")
            return 1, self._res("checkpoint", "CHECKPOINT", bid)
        if bid in self.far_seen and hdr.time > now + self.limits.FUTURE_KEEP:
            return 1, Result("too_far", None, bid)
        parent = self.tree.get(hdr.prev)
        if parent is None:
            pb = self.bad.get(hdr.prev)
            if pb is not None and pb[1] in ("checkpoint", "parent"):
                self._remember_bad(bid, pb[0], pb[1])
                return 1, self._res("checkpoint" if pb[1] == "checkpoint" else "invalid_header",
                                    pb[0] if pb[1] == "checkpoint" else "E_PARENT", bid,
                                    penalty=0)
            return self._take_orphan(peer, hbs, i, bid, hdr)
        if parent.status == st.INVALID:
            self._remember_bad(bid, "E_PARENT", "parent")
            return 1, self._res("invalid_header", "E_PARENT", bid)
        if hdr.time > now + self.limits.FUTURE_KEEP:
            self.far_seen[bid] = True
            while len(self.far_seen) > self.limits.FAR_SEEN:
                self.far_seen.popitem(last=False)
            return 1, Result("too_far", None, bid)
        if self._is_leaf_extension(parent):
            return 1, self._single(peer, hb, hdr, bid, parent, now, hbs[i:])
        return self._fork_run(peer, hbs, i, parent, now)

    def _note_offer(self, rec, peer):
        m = self.missing.get(rec.id)
        if m is not None and peer is not None and len(m["from"]) < 16:
            m["from"][peer] = None

    def _take_orphan(self, peer, hbs, i, bid, hdr):
        """07 §5: a header with an unknown parent is kept in the bounded list; never a proof of work."""
        added = 0
        j = i
        want = [hdr.prev]
        while j < len(hbs) and added < self.limits.ORPHANS_PER_PEER:
            if j > i:
                try:
                    h2, b2 = lib.check_unparented(self.params, hbs[j]) if len(hbs[j]) == 194 else (None, None)
                except BlockError:
                    break
                if h2 is None or self.tree.get(b2) is not None:
                    break
            else:
                h2, b2 = hdr, bid
            if self.orphans.add(b2, peer, hbs[j], "parent", h2.prev):
                added += 1
            j += 1
        return len(hbs) - i, Result("unknown_parent", None, bid, want=want)

    # -- one header that extends the tip (07 §2: a header on any other stored block is a sequence, `_fork_run`); its
    # epoch is the tip's or the next, so the node always holds its RandomX data (07 §5)
    def _single(self, peer, hb, hdr, bid, parent, now, rest=()):
        view = self.tree.view_of(parent)
        try:
            lib.check_header(self.params, hb, view, pow=False)
        except BlockError as e:
            if e.code == "E_VERSION":
                self._version_probe(parent, list(rest) or [hb], view)
                self._remember_bad(bid, e.code, "version")
            return self._res("invalid_header", e.code, bid)
        try:
            lib.check_pow(self.params, hdr, hb)
        except BlockError as e:
            self._remember_bad(bid, e.code, "pow")
            return self._res("invalid_header", e.code, bid)
        self._store_headers(peer, [(hb, hdr, bid)], parent, now)
        return Result("accepted", None, bid, relay=True)

    def _store_headers(self, peer, items, parent, now):
        """Store passed headers (brief V-1) in one transaction, then mark their bodies wanted."""
        work = parent.work
        rows = []
        for hb, hdr, bid in items:
            work += self._unit(hdr.target_int)
            rows.append((bid, hdr.height, hdr.prev, hb, work))
        mx = self.max_unit
        for hb, hdr, bid in items:
            mx = max(mx, self._unit(hdr.target_int))
        with self.store.tx(full=False):
            for bid, h, prev, hb, w in rows:
                self.store.insert_header(bid, h, prev, hb, w, st.HEADER, now)
            if mx != self.max_unit:
                self.store.set_meta("max_unit", mx.to_bytes(33, "big"))
        self.max_unit = mx
        for bid, h, prev, hb, w in rows:
            self._fresh.add(bid)
            self.side.add(bid, prev, w, len(hb))
            self.tree.refresh(bid)
            self.missing[bid] = {"seen": now, "out": {}, "from": {peer: None} if peer is not None else {}}
            self._release_queue.append(bid)
        self._cap_missing()
        self._trim_side()

    def _cap_missing(self):
        while len(self.missing) > self.limits.MAX_MISSING:
            old = next(iter(self.missing))
            self._forget(old)

    # -- a sequence that forks off a block (07 §2, brief B-3)
    def _fork_run(self, peer, hbs, i, parent, now):
        lim = self.limits
        tip = self.tip
        fork, path = self.tree.fork_of(parent)
        if fork is None:
            raise NodeFault("a stored header does not descend from the first block")
        # (1) the fork is where the reorg limit still lets the node leave its chain
        own = tip.work - fork.work
        if not self.catching_up and lim.reorg_refused(own, fork.unit_work):
            self._alarm("reorg", "a chain forks off deeper than the reorg limit", key=fork.id)
            return 1, Result("refused_deep", "REORG_LIMIT", self._bid(hbs[i]))
        # (2) 02 §2 on the whole sequence, without any proof of work
        run, view = [], self.tree.view_of(parent)
        cur_parent_id = parent.id
        j = i
        while j < len(hbs) and len(run) < lim.MAX_HEADERS_PER_OFFER:
            hb = hbs[j]
            if len(hb) != 194:
                break
            try:
                hdr, bid = lib.check_unparented(self.params, hb)
            except BlockError:
                break
            if hdr.prev != cur_parent_id or self.tree.get(bid) is not None:
                break
            cp = self.checkpoints.get(hdr.height)
            if cp is not None and cp != bid:
                self._remember_bad(bid, "CHECKPOINT", "checkpoint")
                return len(hbs) - i, self._res("checkpoint", "CHECKPOINT", bid)
            if hdr.time > now + lim.FUTURE_KEEP:
                return len(hbs) - i, Result("too_far", None, bid)
            try:
                lib.check_header(self.params, hb, view, pow=False)
            except BlockError as e:
                if e.code == "E_VERSION":
                    self._version_probe(parent, [r[0] for r in run] + list(hbs[j:]), self.tree.view_of(parent))
                return len(hbs) - i, self._res("invalid_header", e.code, bid)
            run.append((hb, hdr, bid))
            view = view.extended(bid, hdr.time, hdr.target_int)
            cur_parent_id = bid
            j += 1
        if not run:
            return 1, self._res("malformed", "SEQUENCE")
        # (3) the chain work the sequence would have
        total = parent.work + sum(self._unit(h.target_int) for _, h, _ in run)
        if total <= tip.work:
            return len(run), Result("dropped", None, run[-1][2])
        # (4) the proofs of work, in order; the first failure drops the whole sequence (V-7: whatever the epochs)
        for hb, hdr, bid in run:
            try:
                lib.check_pow(self.params, hdr, hb)
            except BlockError as e:
                self._remember_bad(bid, e.code, "pow")
                return len(run), self._res("invalid_header", e.code, bid)
        # (5) store them; their bodies are wanted
        anchor = parent
        self._store_headers(peer, run, anchor, now)
        return len(run), Result("accepted", None, run[-1][2], relay=True)

    def _bid(self, hb):
        return lib.codec.block_id(self.params, bytes(hb[:194]))

    # -- the version alarm (07 §5, brief B-9)
    def _version_probe(self, parent, hbs, view):
        """Headers from `parent` on of which the first failed only 02 §2.5. The part of them that links and passes 02
        §2 without the version check, and then its proofs of work in order (each computed once, `_version_seen`), is a
        chain of newer-version headers; its chain work is what `version_state` compares with the tip. Nothing is
        stored. The cheap check comes first: if the whole part would not have more work than the tip, no hash."""
        work = parent.work
        v = view
        run = []
        for hb in hbs[:self.limits.MAX_HEADERS_PER_OFFER]:
            try:
                hdr, bid, _ = lib.check_header(self.params, hb, v, pow=False, ignore_version=True)
            except (BlockError, lib.UnknownParent):
                break                                    # the part that links and passes is what counts
            work += self._unit(hdr.target_int)
            run.append((hb, hdr, bid, work))
            v = v.extended(bid, hdr.time, hdr.target_int)
        if work <= self.tip.work:
            return
        best = parent.work
        for hb, hdr, bid, w in run:
            if bid not in self._version_seen:
                try:
                    lib.check_pow(self.params, hdr, hb)
                except BlockError:
                    break
                self._version_seen[bid] = True
                while len(self._version_seen) > self.limits.BAD_HEADERS:
                    self._version_seen.popitem(last=False)
            best = w
        if best > self._version_work:
            self._version_work = best
        self._version_update()

    # ------------------------------------------------------------ orphans and what waits for a header
    def _drain_releases(self, now):
        """The headers stored since the last drain: what waited for them takes the normal path (07 §5)."""
        guard = 0
        while self._release_queue and guard < 10000:
            guard += 1
            bid = self._release_queue.pop(0)
            for ob, peer, hb, kind, parent in self.orphans.take_children(bid):
                self._header_run(peer, [hb], 0, now)

    # ------------------------------------------------------------ offer_block / offer_body
    def offer_block(self, peer, block, now):
        return self._guard(self._offer_block, peer, block, now)

    def _offer_block(self, peer, block, now):
        self._resume_pending(now)
        if not _bytes_like(block):
            return self._finish(self._res("malformed", "TYPE"))
        bb = bytes(block)
        if len(bb) < 194:
            return self._finish(self._res("not_a_block", "E_SIZE"))
        hb, body = bb[:194], bb[194:]
        hdr, bid, err = self._pre(hb)
        if err is not None:
            return self._finish(err)
        rec = self.tree.get(bid)
        if rec is None:
            used, item = self._header_run(peer, [hb], 0, now)
            self._drain_releases(now)
            if item.status != "accepted":
                return self._finish(item)
            rec = self.tree.get(bid)
            if rec is None:                     # cannot happen while `_fresh` keeps it; never an AttributeError
                return self._finish(Result("dropped", None, bid))
        return self._finish(self._take_body(peer, rec, body, now))

    def offer_body(self, peer, block_id, body, now):
        return self._guard(self._offer_body, peer, block_id, body, now)

    def _offer_body(self, peer, block_id, body, now):
        self._resume_pending(now)
        if not _bytes_like(block_id) or not _bytes_like(body) or len(block_id) != 32:
            return self._finish(self._res("malformed", "TYPE"))
        rec = self.tree.get(bytes(block_id))
        if rec is None:
            return self._finish(Result("unknown_header", None, bytes(block_id)))
        return self._finish(self._take_body(peer, rec, bytes(body), now))

    def _take_body(self, peer, rec, body, now):
        """A body for a header that passed 02 §2 and §3: 02 §4 first (V-1), then what the parent allows."""
        if rec.status == st.INVALID:
            return self._res("invalid_known", rec.code, rec.id)
        if rec.status == st.VALID or self.store.has_body(rec.id):
            return Result("known", None, rec.id)
        hdr = lib.codec.decode_header(rec.raw)
        try:
            lib.check_body(self.params, hdr, body)
        except BlockError as e:
            return self._res("wrong_body", e.code, rec.id)
        # 07 §1: a block ahead of the clock is held, not connected
        if rec.time > now + self.limits.FUTURE_LIMIT:
            return self._hold(rec, body)
        parent = self.tree.get(rec.parent)
        if parent.status == st.VALID:
            res = self._connect(rec, body, now)
            res.relay = res.status == "accepted" and self.tip.id == rec.id     # news is a new tip only (INTERFACE §2)
            return res
        if parent.status == st.INVALID:
            self._mark_invalid(rec, "E_PARENT")
            return self._res("invalid_header", "E_PARENT", rec.id)
        # brief V-8: the parent is not fully checked: 2.1 to 5.7 now, the rest when its state exists
        try:
            lib.apply(self.params, None, self.tree.view_of(parent), rec.raw + body)
        except PendingParent:
            self._put_body(rec, body)
            return Result("pending_parent", None, rec.id)
        except BlockError as e:
            return self._block_failed(rec, e)
        raise NodeFault("a block was valid without a state")

    def _put_body(self, rec, body):
        with self.store.tx(full=False):
            self.store.put_body(rec.id, body)
        self.side.set_size(rec.id, len(rec.raw) + len(body))
        self.missing.pop(rec.id, None)
        self._trim_side()

    def _hold(self, rec, body):
        if rec.id not in self.held:
            self._put_body(rec, body)
        return Result("held" if self._add_held(rec) else "hold_full", None, rec.id)

    def _add_held(self, rec):
        """Puts a block whose body is stored on the hold list; False if it is the one that finds no room. The block
        dropped to make room loses its body and is missing again. No connected peer is asked for it before it can
        connect: until then it would only be dropped again."""
        dropped = self.held.add(rec.id, rec.time)
        if dropped is None:
            return True
        with self.store.tx(full=False):
            self.store.drop_body(dropped)
        r = self.tree.get(dropped)
        if r is not None:
            self.side.set_size(dropped, len(r.raw))
            if r.status == st.HEADER:
                self.missing[dropped] = {"seen": r.seen, "out": {}, "from": {}}
                for pi in self.peers.values():
                    pi.asked.setdefault(dropped, [None, 0])[0] = r.time - self.limits.FUTURE_LIMIT
        return dropped != rec.id

    def _block_failed(self, rec, e):
        if e.outcome == WRONG_BODY:
            return self._res("wrong_body", e.code, rec.id)
        self._mark_invalid(rec, e.code)
        if e.outcome == INVALID_HEADER:
            return self._res("invalid_header", e.code, rec.id)
        return self._res("invalid_block", e.code, rec.id)

    def _mark_invalid(self, rec, code, child_code="E_PARENT"):
        """Remembered for good, with its code; everything built on it is E_PARENT (brief V-3)."""
        todo, ids = [rec.id], []
        seen = {rec.id}
        while todo:
            b = todo.pop()
            ids.append(b)
            for c in self.store.children(b):
                cid = bytes(c[0])
                if cid not in seen:
                    seen.add(cid)
                    todo.append(cid)
        with self.store.tx(full=False):
            for b in ids:
                self.store.set_status(b, st.INVALID, code if b == rec.id else child_code)
                self.store.drop_body(b)
        for b in ids:
            self.side.remove(b)
            self.tree.refresh(b)
            self.missing.pop(b, None)
            self.held.remove(b)

    def _forget(self, bid):
        """Forget a header and everything built on it (07 §5, 24 hours without a body); it can be learned again."""
        todo, ids, seen = [bid], [], {bid}
        while todo:
            b = todo.pop()
            ids.append(b)
            for c in self.store.children(b):
                cid = bytes(c[0])
                if cid not in seen:
                    seen.add(cid)
                    todo.append(cid)
        with self.store.tx(full=False):
            for b in ids:
                self.store.delete_header(b)
        for b in ids:
            self.side.remove(b)
            self.tree.drop(b)
            self.missing.pop(b, None)
            self.held.remove(b)

    # ------------------------------------------------------------ connecting a block (02 complete, then B-1, B-4)
    def _connect(self, rec, body, now):
        res = self._connect_one(rec, body, now)
        if res.status == "accepted":
            self._connect_children(rec, now)
        return res

    def _connect_children(self, rec, now):
        queue = [rec.id]
        guard = 0
        while queue and guard < 100000:
            guard += 1
            pid = queue.pop(0)
            for c in self.tree.children(pid):
                if c.status != st.HEADER or not self.store.has_body(c.id):
                    continue
                if c.time > now + self.limits.FUTURE_LIMIT:
                    if c.id not in self.held:
                        self._add_held(c)
                    continue
                self.held.remove(c.id)
                r = self._connect_one(c, self.store.body(c.id), now)
                if r.status == "accepted":
                    queue.append(c.id)

    def _connect_one(self, rec, body, now):
        parent = self.tree.get(rec.parent)
        pstate = self.states.get(parent)
        view = self.tree.view_of(parent)
        try:
            ns, hdr, bid = lib.apply(self.params, pstate, view, rec.raw + body)
        except BlockError as e:
            return self._block_failed(rec, e)
        self._commit_valid(rec, body, ns, now)
        return Result("accepted", None, rec.id, relay=True)

    def _commit_valid(self, rec, body, state, now):
        tip = self.tip
        becomes_best = rec.work > tip.work                            # B-1: on equal work the first chain stays
        fork, path = None, None
        if becomes_best:
            if rec.parent == tip.id:
                fork, path = self.tree.get(tip.id), [rec]
            else:
                fork, path = self.tree.fork_of(rec)
                own = tip.work - fork.work
                if not self.catching_up and self.limits.reorg_refused(own, fork.unit_work):
                    self._alarm("reorg", "a chain with more work forks off deeper than the reorg limit", key=fork.id)
                    becomes_best = False
        fname = self.states.write_file(rec, state) if becomes_best else None
        rolled = []
        if becomes_best and fork.id != tip.id:
            rolled = [self.store.best_id(h) for h in range(fork.height + 1, tip.height + 1)]
        with self.store.tx(full=True):
            self.store.put_body(rec.id, body)
            self.store.set_status(rec.id, st.VALID)
            if becomes_best:
                self.store.set_best(fork.height, [r.id for r in path])
                if fname:
                    self.store.add_statefile(rec.id, rec.height, fname)
        self.tree.refresh(rec.id)
        self.missing.pop(rec.id, None)
        self.held.remove(rec.id)
        if not becomes_best:
            self.side.set_size(rec.id, len(rec.raw) + len(body))
            self.states.remember_side(rec.id, state)
            self._trim_side()
            return
        for r in path:
            self.side.remove(r.id)                                    # on the best chain now: never trimmed
        for bid in rolled:                                            # given up: kept as a side branch
            r = self.tree.get(bid)
            self.side.add(bid, r.parent, r.work, len(r.raw) + len(self.store.body(bid) or b""))
        old = tip
        new = self.tree.get(rec.id)
        self.tip = Tip(new.id, new.height, new.time, new.work, new.raw, state)
        if fname:
            self.states.listed(rec, fname)
        if rec.parent == old.id:
            self.states.set_tip(new, state)
        else:
            self.states.rebuild_window(new, state)
        depth = old.height - fork.height
        if depth > 0:
            self._ev("reorg", depth=depth, fork=fork.id, old_tip=old.id)
        self._ev("tip", id=new.id, height=new.height)
        self._on_new_tip(old, path, rolled, now)
        if self._version_work:
            self._version_update()
        if fname:
            self._prune_files()
        self._trim_side()                     # blocks given up are kept on the side, and a branch may no longer be ahead

    def _on_new_tip(self, old, path, rolled, now):
        """Hooks that follow a new tip: the waiting list (brief B-5, W-8)."""
        if self.waiting is not None:
            self.waiting.on_new_tip(old, path, rolled, now)

    # ------------------------------------------------------------ state files and their pruning (ST-3)
    def lowest_fork_height(self):
        """The lowest height at which a reorg can still leave the best chain: the smallest fork height whose
        `own` work is not refused (limits.reorg_refused). The scan stops once `own` is above the limit even for the
        hardest block ever seen, so it does not run to the first block on a normal chain."""
        tip = self.tip
        if self.catching_up:
            return self.g0
        lowest = tip.height
        hi = tip.height
        while hi >= self.g0:
            lo = max(self.g0, hi - 511)
            for h, w, raw in self.store.best_chain_desc(lo, hi):
                own = tip.work - st.work_from_bytes(w)
                if self.limits.reorg_refused(own, self.max_unit):     # refused even at the hardest block ever seen
                    return lowest
                target = int.from_bytes(raw[50:82], "big")
                if not self.limits.reorg_refused(own, self._unit(target)):
                    lowest = h
            hi = lo - 1
        return lowest

    def _prune_files(self):
        L = self.lowest_fork_height()
        files = self.states.files
        best = [(h, i, n) for i, (h, n) in files.items() if self.store.best_id(h) == i]
        at_or_below = [x for x in best if x[0] <= L]
        keep = {i for h, i, n in best if h > L}
        if at_or_below:
            keep.add(max(at_or_below)[1])
        drop = [(i, n) for i, (h, n) in files.items() if i not in keep]
        if not drop:
            return
        with self.store.tx(full=False):
            for i, n in drop:
                self.store.drop_statefile(i)
        for i, n in drop:
            del files[i]
            self.states.bad_files.discard(i)
            self.store.remove_file(n)

    # ------------------------------------------------------------ pending work at start
    def _resume_pending(self, now):
        if not self._resume:
            return
        ids, self._resume = self._resume, []
        for bid in ids:
            rec = self.tree.get(bid)
            if rec is None or rec.status != st.HEADER:
                continue
            parent = self.tree.get(rec.parent)
            if parent is not None and parent.status == st.VALID:
                if rec.time > now + self.limits.FUTURE_LIMIT:
                    self._add_held(rec)
                else:
                    r = self._connect_one(rec, self.store.body(rec.id), now)
                    if r.status == "accepted":
                        self._connect_children(rec, now)
        self._events = []

    # ------------------------------------------------------------ tick (07 §1, §5)
    def tick(self, now):
        return self._guard(self._tick, now)

    def _tick(self, now):
        self._resume_pending(now)
        lim = self.limits
        for bid in self.held.due(now + lim.FUTURE_LIMIT):
            self.held.remove(bid)
            rec = self.tree.get(bid)
            if rec is None or rec.status != st.HEADER:
                continue
            body = self.store.body(bid)
            parent = self.tree.get(rec.parent)
            if body is not None and parent is not None and parent.status == st.VALID:
                r = self._connect_one(rec, body, now)
                if r.status == "accepted":
                    self._connect_children(rec, now)
        # 07 §5: forget a header that has had no body for 24 hours
        for bid in list(self.missing):
            m = self.missing.get(bid)
            if m is None:
                continue
            if m["seen"] + lim.MISSING_SECONDS > now:
                break
            self._forget(bid)
        if self.waiting is not None:
            self.waiting.tick(now)
        w = self.clock_warning(now)
        if w is not None and not self._clock_warned:
            self._ev("clock_warning", seconds=w)
        self._clock_warned = w is not None
        return self._finish(Result("known")).events

    # ------------------------------------------------------------ peers (07 §1, §5)
    def peer_connected(self, peer, outgoing, now):
        if peer in self.peers or len(self.peers) < self.limits.MAX_PEERS:
            self.peers[peer] = Peer(bool(outgoing), now)

    def peer_gone(self, peer):
        p = self.peers.pop(peer, None)
        if p is None:
            return
        for bid in p.asked:
            m = self.missing.get(bid)
            if m is not None:
                m["out"].pop(peer, None)

    def peer_clock(self, peer, their_clock, now):
        p = self.peers.get(peer)
        if p is not None and isinstance(their_clock, int):
            p.clock = their_clock - now          # 07 §1: how far the peer's clock was ahead of ours when it said so

    def clock_warning(self, now):
        """07 §1: each outgoing peer that stated a clock has left `their_clock - now` (negative: behind). With at least
        CLOCK_MIN_PEERS of them the middle number (the lower of the two with an even count) is compared with 0; if it is
        more than CLOCK_OFF seconds away, the result is the node's clock minus the peers' (that is, minus the middle
        number), else None. `now` is not read. Nothing else changes."""
        vals = sorted(p.clock for p in self.peers.values() if p.outgoing and p.clock is not None)
        if len(vals) < self.limits.CLOCK_MIN_PEERS:
            return None
        mid = vals[(len(vals) - 1) // 2]
        return -mid if abs(mid) > self.limits.CLOCK_OFF else None

    def wanted(self, now):
        """07 §5 and brief B-8: for each missing body, at most WANT_PEERS peers in all that are asked at a time. A peer
        is not asked for a body while that ask is open. An ask that failed (`ask_failed`, or no body within ASK_TIMEOUT)
        frees its slot at once; the same peer may be asked for that body again only after a wait that doubles with each
        failure (ASK_RETRY up to ASK_RETRY_MAX), and peers never asked for it come first. A held block (07 §1) has its
        body stored, so it is never missing."""
        lim = self.limits
        out = []
        scanned = 0
        connected = list(self.peers)
        for bid, m in self.missing.items():
            scanned += 1
            if scanned > lim.WANTED_SCAN or len(out) >= lim.WANTED_BATCH:
                break
            for pr in [q for q, t in m["out"].items() if t + lim.ASK_TIMEOUT <= now]:
                self._ask_over(pr, bid, m, m["out"][pr] + lim.ASK_TIMEOUT)
            slots = lim.WANT_PEERS - len(m["out"])
            if slots <= 0 or not connected:
                continue
            order = list(m["from"]) + connected
            cands = []
            for again in (False, True):                  # peers never asked for this body first, then those whose wait is over
                for pr in order:
                    if len(cands) >= slots:
                        break
                    pi = self.peers.get(pr)
                    if pi is None or pr in m["out"] or pr in cands:
                        continue
                    a = pi.asked.get(bid)
                    if (a is not None) != again or a is not None and (a[0] is None or a[0] > now):
                        continue
                    cands.append(pr)
            if cands:
                out.append((bid, cands))
        return out

    def asked(self, peer, block_id, now):
        pi = self.peers.get(peer)
        bid = bytes(block_id)
        m = self.missing.get(bid)
        if pi is None or m is None:
            return
        if len(pi.asked) >= 2 * self.limits.MAX_MISSING:            # entries of bodies that came: no longer needed
            pi.asked = {k: v for k, v in pi.asked.items() if k in self.missing}
        a = pi.asked.setdefault(bid, [None, 0])
        a[0] = None
        m["out"][peer] = now

    def ask_failed(self, peer, block_id, now):
        """07 §5: the ask of `peer` for this body ended without the body (an error, a timeout, an answer without it). Its
        slot is free for another peer at once; this peer may be asked for it again after its wait (see `wanted`)."""
        bid = bytes(block_id)
        m = self.missing.get(bid)
        if m is not None and peer in m["out"]:
            self._ask_over(peer, bid, m, now)

    def _ask_over(self, peer, bid, m, now):
        m["out"].pop(peer, None)
        pi = self.peers.get(peer)
        a = None if pi is None else pi.asked.get(bid)
        if a is None or a[0] is not None:
            return
        lim = self.limits
        a[0] = now + min(lim.ASK_RETRY_MAX, lim.ASK_RETRY << min(a[1], 20))
        a[1] += 1

    # ------------------------------------------------------------ reading
    def status(self, block_id):
        rec = self.tree.get(bytes(block_id))
        if rec is None:
            return "unknown"
        if rec.status == st.INVALID:
            return "invalid"
        if rec.status == st.VALID:
            return "best" if self.tree.on_best(rec) else "valid"
        if rec.id in self.held:
            return "held"
        return "header"

    def header(self, block_id):
        rec = self.tree.get(bytes(block_id))
        return None if rec is None else rec.raw

    def block(self, block_id):
        rec = self.tree.get(bytes(block_id))
        if rec is None or rec.status != st.VALID:
            return None
        if rec.height == self.g0:
            return rec.raw
        return rec.raw + self.store.body(rec.id)

    def next_target(self, parent_id):
        """The target (an integer) that the node's header chain demands of a block built on `parent_id` (02 §2.7, 04 §2), or
        None when the node does not hold that header as passed (unknown, or remembered as invalid). Reads the stored
        headers only: no hash, no signature, nothing is stored, and nothing is raised."""
        try:
            rec = self.tree.get(bytes(parent_id))
            if rec is None or rec.status == st.INVALID:
                return None
            return self.tree.view_of(rec).next_target()
        except (TypeError, ValueError):
            return None

    def knows(self, addr):
        """Whether the state that the next block reads (S' of 01 §9 at a version change, else the tip's state) holds the
        address, as 02 §6.1 counts it for MAX_NEW_MEMBERS. No hash, no signature; nothing is raised."""
        try:
            return bytes(addr) in lib.next_state(self.params, self.tip.state, self.tip.height).accounts
        except (TypeError, ValueError):
            return False

    def id_at(self, height):
        return self.store.best_id(height)

    def headers_from(self, height, count):
        count = max(0, min(int(count), self.limits.MAX_HEADERS_PER_OFFER))
        rows = self.store.best_chain_desc(height, height + count - 1) if count else []
        return [bytes(r[2]) for r in reversed(rows)]

    def blocks_from(self, height, max_bytes):
        out, total = [], 0
        for h, bid in self.store.best_range(height, height + 4095):
            b = self.block(bid)
            if out and total + len(b) > max_bytes:
                break
            out.append(b)
            total += len(b)
        return out

    # ------------------------------------------------------------ the waiting list (waiting.py) and templates
    def offer_tx(self, peer, tx_bytes, now):
        return self._guard(lambda: self._finish(self.waiting.offer_tx(peer, tx_bytes, now)))

    def offer_snapshot(self, peer, snap_bytes, now):
        return self._guard(lambda: self._finish(self.waiting.offer_snapshot(peer, snap_bytes, now)))

    def waiting_txs(self):
        return self.waiting.txs()

    def waiting_snapshot(self):
        return self.waiting.snapshot()

    def waiting_ids(self, limit=6008):
        return self.waiting.ids_in_order(limit)

    def waiting_tx(self, txid):
        return self.waiting.by_id(txid)

    def waiting_info(self, limit=500):
        return self.waiting.info(limit)

    def locate(self, ids):
        """The first of at most 64 block ids that is on the best chain, as (id, height); the first block of the chain,
        (its id, GENESIS_HEIGHT), if none is. None (no exception) for more than 64 ids or an id that is not 32 bytes."""
        if not isinstance(ids, (list, tuple)) or len(ids) > 64:
            return None
        if any(not isinstance(i, (bytes, bytearray)) or len(i) != 32 for i in ids):
            return None
        for i in ids:
            rec = self.tree.get(bytes(i))
            if rec is not None and rec.status == st.VALID and self.tree.on_best(rec):
                return rec.id, rec.height
        return self.store.best_id(self.g0), self.g0

    def template(self, miner, split, now, extranonce=0):
        from .template import build_template
        return build_template(self, miner, split, now, extranonce)
