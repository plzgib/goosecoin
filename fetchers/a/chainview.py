"""Fetcher A: its own copy of the chain, kept from the node (PROTOCOL 4)."""
import json
import urllib.error
import urllib.request
from collections import namedtuple

from goose3 import get_params  # noqa: F401
from goose3.block import apply_block_ex, decode_block
from goose3.difficulty import HeaderChain

from .. import wire

Pub = namedtuple("Pub", "tip tip_id tip_time state")


def http_json(url, timeout=10):
    with urllib.request.urlopen(url, timeout=timeout) as r:
        return json.loads(wire.read_capped(r, wire.MAX_NODE_ANSWER))


class ChainView:
    # A whole state costs megabytes, so few are kept: those of the last KEEP blocks, for the usual short
    # reorganisation, and those a snapshot can be built on (see _prune).
    KEEP = 12

    def __init__(self, params, node, view, base_step=120):
        self.p, self.node, self.view, self.step = params, node.rstrip("/"), view, base_step
        self.reset()

    def reset(self):
        p = self.p
        self.g0 = p.GENESIS_HEIGHT
        self.hc = HeaderChain(p)
        self.states = {self.g0: p.genesis_state()}
        self.flags = {}                       # height -> True for a block with a snapshot
        self.seats = wire.Seats(p.ORACLE_KEYS)
        self.synced = False                   # True once the copy has reached the node's tip, until it is cut
        self._pub()

    def _pub(self):
        t = self.hc.tip_height
        self.pub = Pub(t, self.hc.tip_id, self.hc.tip_time, self.states[t])

    @property
    def tip(self):
        return self.hc.tip_height

    def id_at(self, h):
        return self.hc.id_at(h)

    def state_at(self, h):
        return self.states.get(h)

    def newest_flag(self):
        return max(self.flags) if self.flags else 0

    def flagged_above(self, h):
        return any(x > h for x in self.flags)

    def _get(self, path):
        sep = "&" if "?" in path else "?"
        return http_json(self.node + path + sep + "view=" + self.view)

    def _node_id(self, h):
        if h == self.g0:
            return self.hc.id_at(h)
        try:
            return bytes.fromhex(self._get("/block/%d" % h)["id"])
        except urllib.error.HTTPError as e:
            if e.code != 404:
                raise                         # busy or failing node: not proof that the block is gone
            return None

    def _usable(self, x):
        """True if the state at x is kept, and with it every state a snapshot can be built on at tip x."""
        low = max(self.g0, x - self.p.SNAP_AGE_BLOCKS + 1)
        return x in self.states and all(b in self.states for b in range(-(-low // self.step) * self.step, x, self.step))

    def truncate(self, h):
        """Go back to h, or below it to the newest height whose states are still kept: the blocks from there
        up to h are applied again. With none left, start again from the first block."""
        h = max((x for x in self.states if x <= h and self._usable(x)), default=None)
        if h is None:
            self.reset()
            return
        self.synced = False
        self.hc = self.hc.truncated(h)
        self.seats.cut(h)
        for x in [x for x in self.states if x > h]:
            del self.states[x]
        for x in [x for x in self.flags if x > h]:
            del self.flags[x]

    def sync(self):
        """Bring the copy to the node's best chain. Returns True if anything changed, `synced` included."""
        t = self._get("/tip")
        th, tid = t["height"], bytes.fromhex(t["id"])
        mt = self.tip
        if th == mt and tid == self.hc.id_at(mt):
            changed, self.synced = not self.synced, True
            return changed
        common = min(mt, th)
        while common > self.g0:
            if self._node_id(common) == self.hc.id_at(common):
                break
            common -= 1
        changed = False
        try:
            if common < mt:
                self.truncate(common)
                changed = True
            a = self.tip + 1
            while a <= th:
                blocks = self._get("/blocks?from=%d&max=100" % a)["blocks"]
                if not blocks:
                    break
                for b in blocks:
                    if b["height"] != self.tip + 1 or bytes.fromhex(b["prev"]) != self.hc.tip_id:
                        return changed
                    if not self._apply(bytes.fromhex(b["hex"])):
                        return changed
                    changed = True
                    self._prune()
                a = self.tip + 1
            return changed
        finally:
            # also when a download fails midway: publish the checked prefix reached so far (a tip that lags,
            # never a wrong one), so the rest of the fetcher does not keep working from a dropped tip
            # (found by SidGrip, community PR #74)
            if self.tip >= th and self.hc.id_at(th) == tid:
                self.synced = True
            self._finish()

    def _prune(self):
        """Besides the last KEEP blocks, keep the multiples of base_step (08 section 9, State used) of twice
        SNAP_AGE_BLOCKS: once for the snapshots, once more so that they are there after going back."""
        t = self.tip
        old = t - 2 * self.p.SNAP_AGE_BLOCKS
        for x in [x for x in self.states if x < t - self.KEEP and (x % self.step or x <= old)]:
            del self.states[x]

    def _finish(self):
        self._prune()
        self._pub()

    def _apply(self, blk):
        try:
            old = self.states[self.tip]
            ns, hdr, bid = apply_block_ex(self.p, old, self.hc, blk)
        except Exception:
            return False
        _, body = decode_block(self.p, blk)
        flag = bool(body.snapshots)                 # there is no blacklist any more (g, 2026-12-02)
        self.hc.append_header(hdr, bid)
        self.states[hdr.height] = ns
        self.seats.block(hdr.height, ns.sci.oracles_at(hdr.height + 1)[1])
        if flag:
            self.flags[hdr.height] = True
        return True
