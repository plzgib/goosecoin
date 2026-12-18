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
    KEEP = 700

    def __init__(self, params, node, view):
        self.p, self.node, self.view = params, node.rstrip("/"), view
        self.reset()

    def reset(self):
        p = self.p
        self.g0 = p.GENESIS_HEIGHT
        self.hc = HeaderChain(p)
        self.states = {self.g0: p.genesis_state()}
        self.flags = {}                       # height -> True for a block with a snapshot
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
            if e.code == 404:
                return None
            raise

    def truncate(self, h):
        if h not in self.states:
            self.reset()
            return
        self.hc = self.hc.truncated(h)
        for x in [x for x in self.states if x > h]:
            del self.states[x]
        for x in [x for x in self.flags if x > h]:
            del self.flags[x]

    def sync(self):
        """Bring the copy to the node's best chain. Returns True if anything changed."""
        t = self._get("/tip")
        th, tid = t["height"], bytes.fromhex(t["id"])
        mt = self.tip
        if th == mt and tid == self.hc.id_at(mt):
            return False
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
            self._finish()

    def _prune(self):
        t = self.tip
        for x in [x for x in self.states if x < t - self.KEEP]:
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
        if flag:
            self.flags[hdr.height] = True
        return True
