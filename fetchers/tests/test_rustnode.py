"""fetchers/deploy/rustnode.py: /blocks comes from one node call, with the ids the node gives them; a node that
is not public is asked block by block. "Try later" (429, 503) never turns /blocks into more calls; /block/H waits
and asks again, so that a fetcher gets past a deep reorganisation."""
import asyncio
import json
import os
import signal
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from types import SimpleNamespace

import pytest

from goose3 import codec, params as P

from fetchers.a.chainview import ChainView as ViewA
from fetchers.b.chainview import ChainView as ViewB
from fetchers.c.chainview import ChainView as ViewC
from fetchers.deploy import rustnode
from fetchers.tests.helpers import GENESIS
from fetchers.tests.test_start_nets import START, free_port

NET = "goosecoin-main-rehearsal"
PARAMS = P.get_params(NET)


def make_chain(n):
    """n linked blocks from height 1, as the bridge must answer them, and their header hex."""
    out, prev = [], PARAMS.CHAIN_ID
    for h in range(1, n + 1):
        hdr = codec.Header(1, h, prev, 1_800_000_000 + 30 * h, b"\x0f" * 32, bytes([h]) * 32, b"\x01" * 32,
                           b"\x02" * 32).encode()
        bid = codec.block_id(PARAMS, hdr)
        out.append(({"height": h, "id": bid.hex(), "prev": prev.hex(), "hex": (hdr + bytes(h)).hex()}, hdr.hex()))
        prev = bid
    return out


class FakeNode:
    """Answers the goosenode calls the bridge uses. batch: the status /p2p/blocks answers with.
    reads: how many /api/block calls succeed before the node answers 429. pauses: what it answers to the first
    /api/block calls. per_second: with it, every call takes one of 60 tokens that come back at that rate."""

    def __init__(self, n=24):
        self.chain, self.batch, self.reads, self.calls = make_chain(n), 200, 1000, []
        self.pauses, self.per_second, self.tokens, self.at, self.lock = [], 0, 60.0, 0.0, threading.Lock()
        node = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def do_GET(self):
                path, _, qs = self.path.partition("?")
                node.calls.append(path)
                code, obj = 429, {"ok": False}
                if node.token():
                    code, obj = node.answer(path, dict(x.split("=", 1) for x in qs.split("&") if x))
                b = json.dumps(obj).encode()
                self.send_response(code)
                self.send_header("Content-Length", str(len(b)))
                self.end_headers()
                self.wfile.write(b)

            def do_POST(self):
                self.rfile.read(int(self.headers["Content-Length"]))
                self.do_GET()

        self.srv = serve(Handler)
        self.url = "http://127.0.0.1:%d" % self.srv.server_address[1]

    def token(self):
        with self.lock:
            now = time.monotonic()
            self.tokens, self.at = min(60.0, self.tokens + (now - self.at) * self.per_second), now
            if self.per_second and self.tokens < 1:
                return False
            self.tokens -= 1
            return True

    def answer(self, path, q):
        if path == "/api/status":
            tip = self.chain[-1][0]
            return 200, {"ok": True, "height": str(tip["height"]), "tip": tip["id"], "time": "1800000000"}
        if path == "/p2p/blocks":
            if self.batch != 200:
                return self.batch, {"ok": False}
            out, total = [], 0
            for b, _ in self.chain[int(q["from"]) - 1:]:
                total += len(b["hex"]) // 2
                if out and total > int(q["bytes"]):
                    break
                out.append(b["hex"])
            return 200, {"ok": True, "blocks": out}
        if path == "/api/block":
            if self.pauses:
                return self.pauses.pop(0), {"ok": False}
            if self.calls.count(path) > self.reads:
                return 429, {"ok": False}
            b, hdr = self.chain[int(q["height"]) - 1]
            return 200, {"ok": True, "id": b["id"], "height": str(b["height"]), "header": hdr, "block": b["hex"]}
        return 404, {"ok": False}

    def blocks(self, a, b):
        return [x for x, _ in self.chain[a - 1:b]]


def serve(handler):
    srv = ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def stop(srv):
    srv.shutdown()
    srv.server_close()


def get(port, path):
    with urllib.request.urlopen("http://127.0.0.1:%d%s" % (port, path), timeout=10) as r:
        return json.loads(r.read())


@pytest.fixture
def node():
    n = FakeNode()
    yield n
    stop(n.srv)


@pytest.fixture
def bridge(node, monkeypatch):
    """The bridge's port, in front of the fake node."""
    monkeypatch.setattr(rustnode, "NODE", node.url)
    monkeypatch.setattr(rustnode, "NET_ID", NET, raising=False)
    srv = serve(rustnode.H)
    yield srv.server_address[1]
    stop(srv)


def test_twenty_blocks_are_one_node_call(node, bridge):
    assert get(bridge, "/blocks?from=3&max=20&view=a")["blocks"] == node.blocks(3, 22)
    assert node.calls == ["/p2p/blocks"]


def test_batch_and_single_block_agree(node, bridge):
    assert get(bridge, "/blocks?from=7&max=1")["blocks"] == [get(bridge, "/block/7")]


def test_past_the_tip_and_max_zero_are_empty(node, bridge):
    assert get(bridge, "/blocks?from=25&max=100") == {"blocks": []}
    assert get(bridge, "/blocks?from=1&max=0") == {"blocks": []}


def test_a_node_that_is_not_public_is_asked_block_by_block(node, bridge):
    node.batch = 404
    assert get(bridge, "/blocks?from=1&max=100")["blocks"] == node.blocks(1, 16)
    assert node.calls.count("/api/block") == 16
    assert get(bridge, "/blocks?from=17&max=100")["blocks"] == node.blocks(17, 24)


@pytest.mark.parametrize("code", [429, 503])
def test_try_later_does_not_fall_back(node, bridge, code):
    node.batch = code
    with pytest.raises(urllib.error.HTTPError) as e:
        get(bridge, "/blocks?from=1&max=20")
    assert e.value.code == 502
    assert node.calls == ["/p2p/blocks"]


def test_a_429_part_way_keeps_the_blocks_fetched_so_far(node, bridge):
    node.batch, node.reads = 404, 5
    assert get(bridge, "/blocks?from=1&max=20")["blocks"] == node.blocks(1, 5)
    assert node.calls.count("/api/block") == 6         # it stops at the first 429


def test_a_429_on_the_first_block_is_an_error_not_an_empty_list(node, bridge):
    node.batch, node.reads = 404, 0
    with pytest.raises(urllib.error.HTTPError) as e:
        get(bridge, "/blocks?from=1&max=20")
    assert e.value.code == 502


@pytest.mark.parametrize("code", [429, 503])
def test_one_block_waits_until_the_node_answers(node, bridge, monkeypatch, code):
    monkeypatch.setattr(rustnode, "PAUSE", 0.01, raising=False)
    node.pauses = [code, code]
    assert get(bridge, "/block/7") == node.blocks(7, 7)[0]
    assert node.calls == ["/api/block"] * 3


def test_one_block_does_not_wait_for_ever(node, bridge, monkeypatch):
    monkeypatch.setattr(rustnode, "PAUSE", 0.01, raising=False)
    node.reads = 0
    with pytest.raises(urllib.error.HTTPError) as e:
        get(bridge, "/block/7")
    assert e.value.code == 502
    assert node.calls == ["/api/block"] * 10


def test_three_fetchers_behind_one_address_follow_a_fork_150_deep(node, bridge, monkeypatch):
    """The node's own limit, 60 reads at once and then 30 a second for the one address, with every pause and the
    rate 5 times faster than in life."""
    from node import Node
    speed = 5
    nd = Node({"net": "goosecoin-3-test", "genesis_time": GENESIS, "params_overrides": {},
               "clock": {"v0": GENESIS, "r0": time.time(), "scale": 1.0}})
    nd.clock = SimpleNamespace(now=lambda: nd.headers.tip_time + nd.p.BLOCK_TIME)       # in step: mining stays cheap

    def held():
        ids = [nd.headers.id_at(h).hex() for h in range(nd.tip + 1)]
        return [({"height": h, "id": ids[h], "prev": ids[h - 1], "hex": nd.blocks[h].hex()},
                 nd.blocks[h][:codec.HEADER_LEN].hex()) for h in range(1, nd.tip + 1)]

    for _ in range(152):
        nd.mine_one()
    node.chain = held()
    monkeypatch.setattr(rustnode, "NET_ID", "goosecoin-3-test")
    monkeypatch.setattr(rustnode, "PAUSE", 0.5 / speed, raising=False)
    url, lock = "http://127.0.0.1:%d" % bridge, threading.RLock()
    a, b, c = ViewA(nd.p, url, "a"), ViewB(nd.p, url, "b"), ViewC(nd.p, url, "c")
    # each fetcher's own pause between two passes
    passes = [(a.sync, 1.0), (lambda: b.sync(lock), 0.15), (lambda: asyncio.run(c.sync()), 0.25)]
    for sync, _ in passes:
        sync()
    assert [a.tip, b.tip, c.tip] == [152] * 3

    nd.reorg(150)
    node.chain = held()
    node.per_second, new = 30 * speed, nd.headers.tip_id
    end = time.monotonic() + 60

    def follow(view, sync, pause):
        while time.monotonic() < end and view.tip != nd.tip:
            try:
                sync()
            except Exception:                  # a refused read: the fetcher's loop tries again
                pass
            time.sleep(pause / speed)

    ts = [threading.Thread(target=follow, args=(v, *p)) for v, p in zip((a, b, c), passes)]
    for t in ts:
        t.start()
    for t in ts:
        t.join()
    assert [v.tip for v in (a, b, c)] == [153] * 3
    assert [v.id_at(153) for v in (a, b, c)] == [new] * 3


def test_start_gives_the_bridge_its_network_and_the_snapshot_nodes(node, tmp_path):
    """The bridge as start.py runs it: its own program, no PYTHONPATH, the network from NET_ID, a finished
    snapshot to every one of SNAPSHOT_URLS."""
    port = free_port()
    env = {k: v for k, v in os.environ.items() if k not in ("PYTHONPATH", "GENESIS_TIME", "PEERS")}
    env.update(NET_ID=NET, POSITION="1", NODE_URL=node.url, KESSLER="http://127.0.0.1:1", DATA_DIR=str(tmp_path),
               BRIDGE_PORT=str(port), PORT=str(free_port()), SNAPSHOT_URLS="%s/one %s/two" % (node.url, node.url))
    p = subprocess.Popen([sys.executable, START], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         start_new_session=True)
    try:
        for _ in range(50):
            try:
                got = get(port, "/blocks?from=1&max=20")
                break
            except OSError:
                time.sleep(0.2)
        else:
            raise AssertionError("the bridge did not answer")
        urllib.request.urlopen("http://127.0.0.1:%d/snapshot" % port, b'{"hex": "00"}', timeout=10).close()
    finally:
        os.killpg(p.pid, signal.SIGKILL)   # the bridge and the fetcher too, not only start.py
        p.wait()
    assert got["blocks"] == node.blocks(1, 20)
    assert "/p2p/blocks" in node.calls
    assert [x for x in node.calls if "snapshot" in x] == ["/one/p2p/snapshot", "/two/p2p/snapshot"]
