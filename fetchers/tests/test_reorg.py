"""A reorganisation, or a view that goes back, deeper than the last states a fetcher keeps: the chain view goes on
from further down (here the first block) and follows the node, instead of stopping on a missing state."""
import asyncio
import threading
import time

import pytest

from fetchers.tests.helpers import GENESIS


def mined(n, miner):
    from node import Node
    nd = Node({"net": "goosecoin-3-test", "genesis_time": GENESIS, "params_overrides": {}, "miner_secret": miner,
               "clock": {"v0": GENESIS + 60, "r0": time.time(), "scale": 60.0}})
    for _ in range(n):
        nd.mine_one()
    return nd


def served(nd):
    hc = nd.headers
    return nd.p, [{"height": h, "id": hc.id_at(h).hex(), "prev": hc.id_at(h - 1).hex(), "hex": nd.blocks[h].hex()}
                  for h in range(1, nd.tip + 1)], hc.id_at(0).hex()


def chain(n, miner):
    return served(mined(n, miner))


class FakeNode:
    """Serves one chain at a time, as the node's /tip, /block/H and /blocks answers."""

    def __init__(self, blocks, g0id):
        self.g0id = g0id
        self.set(blocks)

    def set(self, blocks):
        self.blocks = blocks

    def answer(self, url):
        path = url.split("://", 1)[1].split("/", 1)[1]
        path, _, q = ("/" + path).partition("?")
        qs = dict(x.split("=", 1) for x in q.split("&") if "=" in x)
        if path == "/tip":
            b = self.blocks[-1]
            return {"height": b["height"], "id": b["id"], "time": 0}
        if path.startswith("/block/"):
            h = int(path.rsplit("/", 1)[1])
            if h == 0:
                return {"height": 0, "id": self.g0id}
            return self.blocks[h - 1]
        if path == "/blocks":
            f, m = int(qs["from"]), int(qs["max"])
            return {"blocks": self.blocks[f - 1:f - 1 + m]}
        raise KeyError(path)


@pytest.fixture(scope="module")
def chains():
    p, a, g = chain(40, 777)
    _, b, g2 = chain(45, 778)                    # another miner: it parts from chain a at the first block
    assert g == g2 and a[0]["id"] != b[0]["id"]
    return p, a, b, g


def test_c_follows_a_reorganisation_deeper_than_its_states(chains, monkeypatch):
    from fetchers.c import chainview as CV
    p, a, b, g = chains
    node = FakeNode(a, g)

    async def get_json(url, timeout=10.0):
        return node.answer(url)

    monkeypatch.setattr(CV, "get_json", get_json)
    monkeypatch.setattr(CV.ChainView, "KEEP_STATES", 10)
    v = CV.ChainView(p, "http://node", "t")
    asyncio.run(v.sync())
    assert v.tip == 40 and sorted(v.states) == [0, *range(30, 41)]
    node.set(b)                                  # every held block is replaced
    asyncio.run(v.sync())
    assert v.tip == 45 and v.hc.tip_id.hex() == b[-1]["id"]
    node.set(b[:20])                             # the view goes back below the states kept
    asyncio.run(v.sync())
    assert v.tip == 20 and v.hc.tip_id.hex() == b[19]["id"]
    node.set(b)
    asyncio.run(v.sync())
    assert v.tip == 45


def test_b_follows_a_view_that_goes_back_below_its_states(chains, monkeypatch):
    from fetchers.b import chainview as CV
    p, a, b, g = chains
    node = FakeNode(a, g)
    monkeypatch.setattr(CV.net, "get_json", lambda url, timeout=8: node.answer(url))
    v = CV.ChainView(p, "http://node", "t", keep_states=10)
    lock = threading.RLock()
    v.sync(lock)
    assert v.tip == 40
    node.set(a[:15])                             # the node's tip is a block held, below the states kept
    v.sync(lock)
    v.sync(lock)
    assert v.tip == 15 and v.tip_id().hex() == a[14]["id"]
    assert v.oracles()[0] == 2                   # the state at the tip is there
    node.set(a)                                  # and the same chain comes back
    v.sync(lock)
    assert v.tip == 40 and v.tip_id().hex() == a[-1]["id"]
    node.set(b)
    v.sync(lock)
    v.sync(lock)
    assert v.tip == 45 and v.tip_id().hex() == b[-1]["id"]
