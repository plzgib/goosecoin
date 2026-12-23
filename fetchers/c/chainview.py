"""The fetcher's own copy of the chain (PROTOCOL section 4): every block applied with goose3.apply_block_ex."""
import asyncio

from goose3 import apply_block_ex
from goose3.block import decode_block
from goose3.difficulty import HeaderChain

from .. import wire
from .net import get_json


class ChainView:
    KEEP_STATES = 12                       # below the tip; further down only the states of _wanted stay

    def __init__(self, params, node_url, view, base_step=120):
        self.p = params
        self.base_step = base_step
        self.node = node_url.rstrip("/")
        self.view = view
        self.g0 = params.GENESIS_HEIGHT
        self.hc = HeaderChain(params)
        self.states = {self.g0: params.genesis_state()}
        self.flagged = []                  # heights of blocks that hold a snapshot that took effect
        self.seats = wire.Seats(params.ORACLE_KEYS)
        self.changed = False
        self.synced = False                # True once the copy has reached the node's tip, until it is cut

    # ------------------------------------------------------------ reading
    @property
    def tip(self):
        return self.hc.tip_height

    @property
    def tip_time(self):
        return self.hc.tip_time

    def state(self, h=None):
        return self.states[self.tip if h is None else h]

    def id_at(self, h):
        if h < self.g0 or h > self.tip:
            return None
        return self.hc.id_at(h)

    def last_flagged(self):
        return self.flagged[-1] if self.flagged else None

    def flagged_above(self, h):
        return bool(self.flagged) and self.flagged[-1] > h

    def last_export(self):
        return self.state().sci.last_export

    # ------------------------------------------------------------ following the node
    def _url(self, path):
        sep = "&" if "?" in path else "?"
        return "%s%s%sview=%s" % (self.node, path, sep, self.view)

    async def sync(self):
        """Bring the copy to the node's tip for this view. Returns True if anything changed, `synced` included."""
        changed = False
        for _ in range(100):
            tip = await get_json(self._url("/tip"))
            if tip["id"] == self.hc.tip_id.hex() and tip["height"] == self.tip:
                if not self.synced:
                    self.synced = changed = True
                return changed
            if tip["height"] > self.tip:
                blocks = (await get_json(self._url("/blocks?from=%d&max=60" % (self.tip + 1))))["blocks"]
                if blocks and blocks[0]["prev"] == self.hc.tip_id.hex():
                    for b in blocks:
                        self._apply(b)
                        await asyncio.sleep(0)       # a block takes a while: let the port answer in between
                    changed = True
                    continue
            # a reorganisation, or a view that went back: find the last common block, cut back to it
            h = min(self.tip, tip["height"])
            while h > self.g0:
                b = await get_json(self._url("/block/%d" % h))
                if b["id"] == self.hc.id_at(h).hex():
                    break
                h -= 1
            if h < self.tip:
                self._cut(h)
                changed = True
        return changed

    def _wanted(self, tip, age):
        """The multiples of base_step less than `age` blocks below `tip`: snapshots are built on their states."""
        first = max(self.g0, tip - age + 1)
        return {x for x in range(first, tip + 1) if x % self.base_step == 0}

    def _cut(self, h):
        """Cut the copy back to height h, or to the newest height below it from which the states kept are enough
        to go on. sync applies the node's blocks from there."""
        self.synced = False
        enough = [x for x in self.states if x <= h and self._wanted(x, self.p.SNAP_AGE_BLOCKS) <= self.states.keys()]
        if not enough:
            # deeper than the states kept (REORG_LIMIT allows that): start again from the first block
            self.hc = HeaderChain(self.p)
            self.states = {self.g0: self.p.genesis_state()}
            self.flagged = []
            self.seats = wire.Seats(self.p.ORACLE_KEYS)
            return
        h = max(enough)
        self.hc = self.hc.truncated(h)
        for x in [k for k in self.states if k > h]:
            del self.states[x]
        self.flagged = [x for x in self.flagged if x <= h]
        self.seats.cut(h)

    def _apply(self, b):
        h = b["height"]
        raw = bytes.fromhex(b["hex"])
        parent = self.states[h - 1]
        ns, hdr, bid = apply_block_ex(self.p, parent, self.hc, raw)
        if bid.hex() != b["id"]:
            raise ValueError("block id differs from the node's")
        _, body = decode_block(self.p, raw)
        flag = bool(body.snapshots)                 # there is no blacklist any more (g, 2026-12-02)
        self.hc.append_header(hdr, bid)
        self.states[h] = ns
        self.seats.block(h, ns.sci.oracles_at(h + 1)[1])
        if flag:
            self.flagged.append(h)
        # a state takes megabytes. The wanted ones stay for twice the age a snapshot can have: after a cut the
        # tip is lower, and they must reach as far below that
        wanted = self._wanted(h, 2 * self.p.SNAP_AGE_BLOCKS)
        for x in [k for k in self.states if k < h - self.KEEP_STATES and k not in wanted]:
            del self.states[x]

    # ------------------------------------------------------------ 08 section 9, State used
    def choose_base(self, base_step, base_depth):
        """The newest multiple of base_step that is at least base_depth below the tip, not below
        GENESIS_HEIGHT and not below the newest flagged block; None if there is none yet."""
        x = self.tip - base_depth
        if x < self.g0:
            return None
        m = x // base_step * base_step
        if m < self.g0:
            return None
        f = self.last_flagged()
        if f is not None and m < f:
            return None
        return m
