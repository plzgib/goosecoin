"""Known headers, their verdicts, side branches and the best chain (07 §2). Headers live in the store;
this file keeps a bounded cache of them and the small views of a chain's last headers that the rules
need (04 §2). Nothing here grows with the height of the chain (brief S-5)."""
import struct
from collections import OrderedDict

from goose3.difficulty import next_target_at
from goose3.pow import work_of_target

from . import store as st

def window_keep(params):
    """Headers a view keeps below its tip: RETARGET_WINDOW + 1 is all 04 §2 reads; a few more for margin.
    It follows the parameter, so a change of RETARGET_WINDOW (60 since 2026-12-02) cannot outgrow it."""
    return params.RETARGET_WINDOW + 4


class Hdr:
    """One known header. A plain value; the node replaces it, it does not edit a published one."""
    __slots__ = ("id", "height", "parent", "raw", "work", "status", "code", "seen", "seq", "time", "target")

    def __init__(self, id, height, parent, raw, work, status, code, seen, seq):
        self.id, self.height, self.parent, self.raw = bytes(id), height, bytes(parent), bytes(raw)
        self.work = work if isinstance(work, int) else st.work_from_bytes(work)
        self.status, self.code, self.seen, self.seq = status, code, seen, seq
        self.time = struct.unpack_from("<Q", self.raw, 42)[0]
        self.target = int.from_bytes(self.raw[50:82], "big")

    @property
    def unit_work(self):
        return work_of_target(self.target)


class View:
    """The headers of the chain that ends in one block: what 02 §2 and 04 §2 read. It has the interface of
    goose3.difficulty.HeaderChain that the rules library uses (tip_id, tip_height, tip_time, next_target)."""
    __slots__ = ("params", "ents", "tip_height", "tip_id", "tip_time")

    def __init__(self, params, ents, tip_height):
        self.params, self.ents, self.tip_height = params, ents, tip_height
        self.tip_id, self.tip_time = ents[tip_height][0], ents[tip_height][1]

    def target_at(self, h):
        return self.ents[h][2]

    def time_at(self, h):
        return self.ents[h][1]

    def next_target(self):
        return next_target_at(self.params, self.tip_height + 1, self.target_at, self.time_at)

    def extended(self, bid, time, target_int):
        ents = dict(self.ents)
        h = self.tip_height + 1
        ents[h] = (bid, time, target_int)
        if h - window_keep(self.params) != self.params.asert_anchor_height:   # 04 §2: ASERT keeps reading the anchor
            ents.pop(h - window_keep(self.params), None)
        return View(self.params, ents, h)


class Tree:
    def __init__(self, store, params, cache_size=8192):
        self.store, self.params = store, params
        self.cache = OrderedDict()
        self.cache_size = cache_size
        self.g0 = params.GENESIS_HEIGHT

    # ------------------------------------------------------------ records
    def _make(self, row):
        r = Hdr(*row)
        self.cache[r.id] = r
        if len(self.cache) > self.cache_size:
            self.cache.popitem(last=False)
        return r

    def get(self, bid):
        r = self.cache.get(bid)
        if r is not None:
            self.cache.move_to_end(bid)
            return r
        row = self.store.header(bid)
        return None if row is None else self._make(row)

    def children(self, bid):
        return [self.get(bytes(row[0])) or self._make(row) for row in self.store.children(bid)]

    def drop(self, bid):
        self.cache.pop(bid, None)

    def refresh(self, bid):
        self.cache.pop(bid, None)
        return self.get(bid)

    def put_new(self, bid, height, parent, raw, work, status, seen, code=None):
        """Called after the commit that inserted the row."""
        return self.refresh(bid)

    # ------------------------------------------------------------ the best chain
    def best_id(self, height):
        return self.store.best_id(height)

    def on_best(self, rec):
        return self.store.best_id(rec.height) == rec.id

    def best_rec(self, height):
        bid = self.store.best_id(height)
        return None if bid is None else self.get(bid)

    # ------------------------------------------------------------ views
    def view_of(self, rec):
        """The view of the chain that ends in `rec`: at most window_keep(params) ancestors are read."""
        ents = {}
        cur = rec
        keep = window_keep(self.params)
        while cur is not None and len(ents) < keep:
            ents[cur.height] = (cur.id, cur.time, cur.target)
            if cur.height <= self.g0:
                break
            cur = self.get(cur.parent)
        # 04 §2 (issue 29): ASERT reads the anchor block for every block after it, far below the window
        a = self.params.asert_anchor_height
        if a is not None and a <= rec.height and a not in ents:
            r = self.ancestor_at(rec, a)
            if r is None:
                raise RuntimeError("the ASERT anchor header is missing")
            ents[a] = (r.id, r.time, r.target)
        return View(self.params, ents, rec.height)

    def ancestor_at(self, rec, height):
        """The block at `height` on the chain that ends in `rec`: down the side branch to the best chain, then the
        best chain at that height."""
        if rec.height >= height:
            ids = self.store.ids_at_height(height)
            if len(ids) == 1:                   # every chain through `height` passes one header held there
                return self.get(ids[0])
        cur = rec
        while cur is not None:
            if cur.height == height:
                return cur
            if cur.height < height:
                return None
            if self.on_best(cur):
                return self.best_rec(height)
            cur = self.get(cur.parent)
        return None

    def fork_of(self, rec):
        """(fork, path): `fork` is the last block of the best chain that `rec` descends from (or is), `path` the
        records above it up to `rec`, lowest first. The walk is as long as the side branch is."""
        path = []
        cur = rec
        while cur is not None and not self.on_best(cur):
            path.append(cur)
            cur = self.get(cur.parent)
        path.reverse()
        return cur, path
