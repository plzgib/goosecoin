"""Waiting sends handed to a peer: a round has its own limit, however many went before."""
from collections import OrderedDict
from types import SimpleNamespace

from goosenode.net.limits import NetLimits
from goosenode.net.sync import Sync


def test_a_round_pushes_at_most_64_however_many_went_before():
    ids = [k.to_bytes(32, "big") for k in range(200)]
    for before in (0, 10, 8191, 8192, 8193):
        node = SimpleNamespace(lim=NetLimits(), clock=None, view=SimpleNamespace(ids=ids, snapshot=None),
                               waiting_tx=lambda tid: tid)
        s, posted = Sync(node), []
        s._pushed["peer"] = OrderedDict((k.to_bytes(32, "big"), True) for k in range(1000, 1000 + before))

        def call(p, method, path, body, *_a, **_kw):
            if method == "POST":
                posted.append(bytes.fromhex(body["tx"]))
            return {"txs": [i.hex() for i in ids[:3]], "snapshot": None}
        s._call = call
        for end in (67, 131):
            s._waiting(SimpleNamespace(url="peer"))
            assert posted == ids[3:end], f"{before} went before"
