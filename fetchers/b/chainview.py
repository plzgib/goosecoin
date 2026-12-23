"""The fetcher's own copy of the chain (PROTOCOL.md section 4)."""
import threading

from goose3 import apply_block_ex
from goose3 import block as gblock
from goose3.difficulty import HeaderChain

from .. import wire
from . import net


class ChainView:
    def __init__(self, params, node_url, view, keep_states=12, base_step=120):
        self.p = params
        self.node = node_url.rstrip("/")
        self.view = view
        self.g0 = params.GENESIS_HEIGHT
        self.keep = keep_states         # whole states kept below the tip, for a short reorganisation
        self.step = base_step           # and those at its multiples: a snapshot is built on one of them
        self.headers = HeaderChain(params)
        self.states = {self.g0: params.genesis_state()}
        self.marks = []                 # heights of blocks that hold a snapshot that took effect
        self.seats = wire.Seats(params.ORACLE_KEYS)
        self.version = 0                # bumped when the tip changes or synced becomes True
        self.synced = False             # True once the copy has reached the node's tip, until it is cut
        self.error = None

    # ---- reading
    @property
    def tip(self):
        return self.headers.tip_height

    def tip_id(self):
        return self.headers.tip_id

    def tip_time(self):
        return self.headers.tip_time

    def id_at(self, h):
        if h < self.g0 or h > self.tip:
            return None
        return self.headers.id_at(h)

    def state_at(self, h):
        return self.states.get(h)

    def tip_state(self):
        return self.states[self.tip]

    def last_mark(self):
        return self.marks[-1] if self.marks else None

    def oracles(self):
        """(k, keys) of the oracle list that signs at the height after the tip."""
        return self.tip_state().sci.oracles_at(self.tip + 1)

    # ---- the base height of 08 section 9 "State used"
    def choose_base(self, step=120, depth=12):
        b = ((self.tip - depth) // step) * step
        if b < self.g0:
            return None
        m = self.last_mark()
        if m is not None and b < m:
            return None
        return b

    # ---- following the node
    def _reset(self):
        """Back to the first block: used when no state kept is old enough to go on from."""
        self.headers = HeaderChain(self.p)
        self.states = {self.g0: self.p.genesis_state()}
        self.marks = []
        self.seats = wire.Seats(self.p.ORACLE_KEYS)
        self.synced = False
        self.version += 1

    def _bases(self, h):
        """The heights whose states a snapshot may need while the tip is at h (08 section 9, State used)."""
        m = h - h % self.step
        while m >= self.g0 and h - m < self.p.SNAP_AGE_BLOCKS:
            yield m
            m -= self.step

    def _rollback(self, h):
        """Back to h, or to the newest height below it that has its own state and all of its bases. The
        blocks in between come from the node again and are applied again, as after a lag."""
        h = max((x for x in self.states if x <= h and all(m in self.states for m in self._bases(x))), default=None)
        if h is None:
            self._reset()
            return
        self.headers = self.headers.truncated(h)
        for x in [x for x in self.states if x > h]:
            del self.states[x]
        while self.marks and self.marks[-1] > h:
            self.marks.pop()
        self.seats.cut(h)
        self.synced = False
        self.version += 1

    def _apply(self, blk):
        old = self.states[self.tip]
        ns, hdr, bid = apply_block_ex(self.p, old, self.headers, bytes.fromhex(blk["hex"]))
        h = hdr.height
        mark = False
        _, body = gblock.decode_block(self.p, bytes.fromhex(blk["hex"]))
        if body.snapshots:                          # there is no blacklist any more (g, 2026-12-02)
            mark = True
        self.headers.append_header(hdr, bid)
        self.states[h] = ns
        self.seats.block(h, ns.sci.oracles_at(h + 1)[1])
        if mark:
            self.marks.append(h)
        # a state is megabytes: past the last few, only bases stay, for twice the age a snapshot may have,
        # so that after a rollback the older ones are still there
        for x in [x for x in self.states if x < h - self.keep]:
            if x % self.step or h - x >= 2 * self.p.SNAP_AGE_BLOCKS:
                del self.states[x]
        self.version += 1

    def sync(self, lock):
        """One pass: follow the node's best chain as this view sees it. Network outside the lock."""
        q = "?view=" + self.view
        changed = False
        for _ in range(50):
            t = net.get_json(self.node + "/tip" + q)
            if t is None:
                return changed
            nh, nid = t["height"], t["id"]
            with lock:
                mine = self.id_at(nh)
                if mine is not None and mine.hex() == nid:
                    if nh < self.tip:
                        self._rollback(nh)
                        changed = True
                        if self.tip < nh:           # it went back further: apply up to nh again
                            continue
                    if not self.synced:
                        self.synced = True
                        self.version += 1           # so that the next tick sweeps the records
                    return changed
                my_tip = self.tip
                my_tip_id = self.tip_id().hex()
            if my_tip >= nh:
                if not self._find_common(lock, nh):
                    return changed
                changed = True
                continue
            d = net.get_json("%s/blocks?from=%d&max=100&view=%s" % (self.node, my_tip + 1, self.view))
            if not d or not d.get("blocks"):
                return changed
            blks = d["blocks"]
            if blks[0]["prev"] != my_tip_id or blks[0]["height"] != my_tip + 1:
                if not self._find_common(lock, my_tip):
                    return changed
                changed = True
                continue
            for blk in blks:
                with lock:
                    if blk["prev"] != self.tip_id().hex():
                        break
                    try:
                        self._apply(blk)
                    except Exception as e:           # a block that does not apply: stop, say so
                        self.error = repr(e)
                        return changed
                    changed = True
        return changed

    def _find_common(self, lock, h):
        """Roll back to the highest height at or below h where the node's block is the one held."""
        while h > self.g0:
            b = net.get_json("%s/block/%d?view=%s" % (self.node, h, self.view))
            if b is None:
                return False
            with lock:
                if self.id_at(h) is not None and self.id_at(h).hex() == b["id"]:
                    break
            h -= 1
        with lock:
            self._rollback(h)
        return True
