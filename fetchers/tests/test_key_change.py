"""The admin replaces one oracle key. The chain keeps its list in ascending key order, so the kept keys can move.
Each fetcher takes the positions from the list in force on its copy of the chain: the new one can start before the
change, the two others go on during it and after a restart, and all of them with the config they always had."""
import asyncio
import hashlib
import json
import threading
import time
import types

import pytest

from goose3 import crypto
from goose3.chain import admin_wallet
from goose3.codec import _Reader, _frame_snapshot
from goose3.science import check_snapshot
from goose3.state import SciState

from fetchers import wire
from fetchers.tests.helpers import GENESIS, KEYS, PKS, conf, raw_post
from fetchers.tests.test_reorg import FakeNode, served

OV = {"ORACLE_DELAY_BLOCKS": 10}
ENTRY = 6                                        # the block with the admin's entry
FIRST = ENTRY + 10                               # the first height the new list signs at
TIP = 24
E = GENESIS + 1                                  # an export every block after the first can take
KNOBS = {"base_step": 2, "base_depth": 2}


def new_key(gone, slot):
    """(secret, pk) of a key that takes position slot once the key at position gone has left."""
    kept = [pk for i, pk in enumerate(PKS) if i != gone]
    for i in range(1000):
        s = hashlib.sha3_256(b"a new oracle %d" % i).digest()
        pk = crypto.wallet_keys(s)[0]
        if sorted(kept + [pk]).index(pk) == slot:
            return s, pk
    raise AssertionError("no such key")


def mined(changes, n):
    """A chain of n blocks; changes: height -> the keys of the oracle set entry in that block."""
    from node import Node
    nd = Node({"net": "goosecoin-3-test", "genesis_time": GENESIS, "params_overrides": OV,
               "clock": {"v0": GENESIS + 60, "r0": time.time(), "scale": 60.0}})
    for h in range(1, n + 1):
        if h in changes:
            nd.pending_txs.append(admin_wallet().oracle_set(nd.p, sorted(changes).index(h), 2, changes[h]))
        nd.mine_one()
    assert nd.pending_txs == []
    return nd


class World:
    def __init__(self, gone, slot):
        self.gone = gone
        self.secret, self.pk = new_key(gone, slot)
        self.kept = [i for i in range(3) if i != gone]
        self.keys = sorted([PKS[i] for i in self.kept] + [self.pk])          # the new list
        self.nd = mined({ENTRY: self.keys}, TIP)
        self.p, self.blocks, g = served(self.nd)
        self.node = FakeNode(self.blocks, g)
        self.now = GENESIS + 100000                                          # every fetcher's clock

    def pos(self, number):
        """The position after the change of the fetcher with that number in the configs."""
        return self.keys.index(self.pk if number == self.gone else PKS[number])


@pytest.fixture(scope="module", params=[(0, 2), (2, 0), (0, 1), (1, 1)],
                ids=["both-move", "both-move-up", "one-moves", "none-moves"])
def chains(request):
    return World(*request.param)


class Service:
    """One fetcher program. What it sends goes to .out as (number of the receiver, path, body as sent, headers)."""

    def __init__(self, w, number, d, mp, secret=None):
        self.w, self.out = w, []
        d.mkdir(exist_ok=True)
        kw = {} if secret is None else {"secret_hex": secret.hex()}
        self.make(mp, conf(d, position=number, node="http://node", params_overrides=OV, knobs=KNOBS,
                           peers={str(j): "http://%d" % j for j in range(3) if j != number}, **kw))
        self.f.clock.now = lambda: w.now

    def sent(self, m):
        host, path = m.url[len("http://"):].split("/", 1)
        if host != "node":
            self.out.append((int(host), "/" + path, m.body, m.headers))

    def close(self):
        pass


class A(Service):
    def make(self, mp, c):
        from fetchers.a import chainview as CV
        from fetchers.a import fetcher as F
        mp.setattr(CV, "http_json", lambda url, timeout=10: self.w.node.answer(url))
        self.f = F.Fetcher(c)
        self.f.next_fetch = float("inf")
        self.f.out.put = lambda key, m: self.sent(m)
        F.FET = self.f
        self.srv, self.port = serve(F.Handler, self.f)

    def step(self):
        self.f._next_poll = 0
        self.f.tick()

    start = step                                 # its run() is this tick in a loop

    def file(self):
        from fetchers.a.fetcher import FileData
        self.f.files[E], self.f.newest_export = FileData(E, bytes(32), {}, 0, self.w.now), E

    def take(self, path, raw, headers):
        st = raw_post(self.port, path, raw, headers)[0]
        self.f._drain_inbox()
        return st

    def finished(self):
        return [x["snap"] for x in self.f.finished]

    def copies(self):
        return self.f.copies

    def place(self):
        return self.f.pos, self.f.peers, self.f.status()["position"]

    def close(self):
        self.srv.shutdown()
        self.srv.server_close()


class B(Service):
    def make(self, mp, c):
        import fetchers.b.__main__ as M
        from fetchers.b import chainview as CV
        from fetchers.b import oracle as O
        get = types.SimpleNamespace(get_json=lambda url, timeout=8: self.w.node.answer(url))
        mp.setattr(CV, "net", get)
        mp.setattr(O, "net", get)
        self.mp, self.O = mp, O
        self.f = M.ORACLE = O.Oracle(c)
        self.f.sender.post, self.f.sender.post_peer = lambda *a, **kw: None, self.sent
        self.srv, self.port = serve(M.H, self.f)

    def start(self):
        """The real start(), without its threads."""
        with pytest.MonkeyPatch.context() as mp:
            mp.setattr(self.O, "threading", types.SimpleNamespace(
                Thread=lambda **kw: types.SimpleNamespace(start=lambda: None)))
            self.f.start()

    def step(self):
        self.f.chain.sync(self.f.lk)
        self.f.tick()

    def file(self):
        from fetchers.b.oracle import FileInfo
        self.f.files[E], self.f.newest = FileInfo(E, bytes(32), 0, {}, self.w.now, 0), E

    def take(self, path, raw, headers):
        st = raw_post(self.port, path, raw, headers)[0]
        self.f.seen = None                       # as when a block has come: B looks at new proposals then
        self.f.tick()
        return st

    def finished(self):
        return [x.snap for x in self.f.finished.values()]

    def copies(self):
        return self.f.copies

    def place(self):
        return self.f.pos, self.f.peers, self.f.status()["position"]

    close = A.close


class C(Service):
    def make(self, mp, c):
        from fetchers.c import chainview as CV
        from fetchers.c.core import Fetcher

        async def get_json(url, timeout=10.0):
            return self.w.node.answer(url)

        mp.setattr(CV, "get_json", get_json)
        self.loop = asyncio.new_event_loop()
        self.loop.run_until_complete(self.build(Fetcher, c))

    async def build(self, Fetcher, c):
        self.f = Fetcher(c)
        self.f._post, self.f._deliver, self.f.spawn = lambda *a: None, self.sent, lambda sent: None
        self.f.started = True

    def start(self):
        """The real run(), up to where its loops begin."""
        async def go():
            task = asyncio.ensure_future(self.f.run())
            while not self.f.started and not task.done():
                await asyncio.sleep(0.01)
            if task.done():
                task.result()
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)
        self.f.started = False
        self.loop.run_until_complete(go())

    def run(self, fn):
        async def go():
            r = fn()
            if asyncio.iscoroutine(r):
                r = await r
            await asyncio.sleep(0)               # what handle() put off with call_soon
            await asyncio.sleep(0)
            return r
        return self.loop.run_until_complete(go())

    def step(self):
        if self.run(self.f.chain.sync):
            self.run(self.f.on_tip)
        self.run(self.f.tick)

    def file(self):
        from fetchers.c.core import ExportFile
        self.f.files[E] = self.f.newest = ExportFile(E, bytes(32), {}, 0, self.w.now, 0)

    def take(self, path, raw, headers):
        low = {k.lower(): v for k, v in headers.items()}
        return self.run(lambda: self.f.handle("POST", path, {}, low, raw, "127.0.0.1"))[0]

    def finished(self):
        return [x.snap for x in self.f.fin.values()]

    def copies(self):
        return self.f.scopies

    def place(self):
        return self.f.position, self.f.peers, self.f.status()["position"]

    def close(self):
        self.loop.run_until_complete(asyncio.sleep(0.01))
        self.loop.close()


def serve(handler, f):
    srv = wire.BoundedThreadingHTTPServer(("127.0.0.1", 0), handler, door=wire.Door(f.conf, f.head_peer))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, srv.server_address[1]


@pytest.fixture
def w(chains, monkeypatch, tmp_path):
    """launch(program, number) starts one with a fresh memory and the folder it had; the node is at block TIP."""
    chains.node.set(chains.blocks)
    chains.now = GENESIS + 100000
    running = []

    def launch(program, number, new=False):
        s = program(chains, number, tmp_path / str(number), monkeypatch, chains.secret if new else None)
        running.append(s)
        return s

    chains.launch = launch
    yield chains
    for s in running:
        s.close()


def carry(services, lost=(), without=None):
    """Deliver what was sent until nobody sends more. Every message must be taken. lost: numbers not running;
    without: a route whose messages get lost."""
    seen = 0
    while any(s.out for s in services.values()):
        for s in services.values():
            box, s.out = s.out, []
            for to, path, raw, headers in box:
                if to in lost or path == without:
                    continue
                assert services[to].take(path, raw, headers) == 200, (path, headers["X-Goose-From"])
                seen += 1
    return seen


def turn_of(w, services, position):
    """Give everybody the export's file, at the start of the first turn of that position."""
    for s in services.values():
        s.file()
    w.now += 300 * next(t for t in range(3) if (E // 14400 + t) % 3 == position)


PAIRS = [(A, B), (B, C), (C, A)]
IDS = ["ab", "bc", "ca"]


@pytest.mark.parametrize("restart", [False, True], ids=["running", "restarted"])
@pytest.mark.parametrize("pair", PAIRS, ids=IDS)
def test_the_two_kept_oracles_go_on_alone(w, pair, restart):
    two = {}
    for program, number in zip(pair, w.kept):
        two[number] = s = w.launch(program, number)
        if restart:
            s.start()
            continue
        w.node.set(w.blocks[:FIRST - 2])         # the new list signs at the height after the next block
        s.step()
        assert s.place()[0] == number
        w.node.set(w.blocks)
        s.step()
    mask = sum(1 << w.pos(n) for n in w.kept)
    for number, s in two.items():
        pos, peers, shown = s.place()
        assert pos == shown == w.pos(number)
        assert peers == {w.pos(j): "http://%d" % j for j in range(3) if j != number}
    turn_of(w, two, w.pos(w.kept[0]))
    for s in two.values():
        s.step()
    assert carry(two, lost=[w.gone]) >= 2
    for s in two.values():
        snap, = s.finished()
        assert snap.signers == mask
        check_snapshot(w.p, w.nd.state_at(TIP), snap, TIP + 1, w.nd.headers.tip_time + 1)


@pytest.mark.parametrize("program,other", PAIRS, ids=IDS)
def test_the_new_fetcher_starts_before_the_change_and_signs_after_it(w, program, other, capfd):
    w.node.set(w.blocks[:ENTRY - 1])             # the admin's entry is not in the chain yet
    new = w.launch(program, w.gone, new=True)
    new.start()
    assert new.place() == (None, {}, None)
    assert "is not in the oracle list" in capfd.readouterr().err
    w.node.set(w.blocks[:FIRST - 2])
    new.step()
    assert new.place() == (None, {}, None) and "height %d" % FIRST in capfd.readouterr().err
    kept = w.launch(other, w.kept[0])
    kept.step()
    both = {w.gone: new, w.kept[0]: kept}
    turn_of(w, both, w.kept[0])                  # the old list is in force: the kept one proposes to the old key
    kept.step()
    msgs, kept.out = [m for m in kept.out if m[0] == w.gone], []
    assert msgs and new.take(*msgs[0][1:]) == 403
    new.step()
    assert new.out == [] and new.finished() == [] and not new.copies()

    w.node.set(w.blocks)
    w.now += 1800                                # another turn, after the change
    for s in both.values():
        s.step()
        s.out = []
    pos = w.pos(w.gone)
    assert new.place()[0] == pos and "position %d " % pos in capfd.readouterr().err
    turn_of(w, both, pos)
    for s in both.values():
        s.step()
    assert carry(both, lost=[w.kept[1]]) >= 2
    for s in both.values():
        assert [x.signers for x in s.finished()][-1] == 1 << pos | 1 << w.pos(w.kept[0])


@pytest.mark.parametrize("taken", [0, GENESIS], ids=["first-export", "later-export"])
@pytest.mark.parametrize("program,other", PAIRS, ids=IDS)
def test_a_finished_snapshot_gets_its_new_positions(w, program, other, taken, monkeypatch):
    """Signed by the two kept oracles, and not in the chain yet when the new list comes into force. The chain took an
    export before this one or not."""
    w.node.set(w.blocks[:FIRST - 2])
    two = {n: w.launch(p, n) for n, p in zip(w.kept, (program, other))}
    for s in two.values():
        s.step()
    turn_of(w, two, w.kept[0])
    for s in two.values():
        s.step()
    carry(two, lost=[w.gone])
    core, = {x.core for s in two.values() for x in s.finished()}
    s = two[w.kept[1]]
    assert s.finished()[0].signers == sum(1 << n for n in w.kept) and s.copies()
    w.node.set(w.blocks[:FIRST - 1])
    w.now += 100                                 # less than a copy lives: only the new list ends it
    place = wire.place

    def after_an_export(seats, sci, *rest):
        sci.last_export = taken                  # no block comes after this one, so its roots are not checked again
        return place(seats, sci, *rest)

    monkeypatch.setattr(wire, "place", after_an_export)
    s.step()
    snap, = [x for x in s.finished() if x.core == core]
    assert snap.signers == sum(1 << w.pos(n) for n in w.kept)
    check_snapshot(w.p, w.nd.state_at(FIRST - 1), snap, FIRST, w.nd.headers.time_at(FIRST - 1) + 1)
    assert not s.copies()                        # and the turn of the old list is over


@pytest.mark.parametrize("program,other", PAIRS, ids=IDS)
def test_a_finished_snapshot_comes_back_with_the_new_list(w, program, other):
    """Signed by a kept oracle and the new one. The chain goes back below the change, where it has one signature that
    counts, and comes forward again: nobody has to sign or send anything once more."""
    w.node.set(w.blocks[:FIRST - 1])
    two = {n: w.launch(p, n, new=n == w.gone) for n, p in zip((w.kept[0], w.gone), (program, other))}
    for s in two.values():
        s.step()
    turn_of(w, two, w.pos(w.kept[0]))
    for s in two.values():
        s.step()
    carry(two, lost=[w.kept[1]])
    s = two[w.kept[0]]
    snap, = s.finished()
    assert snap.signers == sum(1 << w.pos(n) for n in two)
    w.now += 300                                 # its own turn is over: it does not propose this one again
    w.node.set(w.blocks[:FIRST - 2])
    s.step()
    assert s.finished() == []
    w.node.set(w.blocks[:FIRST - 1])
    s.step()
    again, = s.finished()
    assert (again.core, again.signers) == (snap.core, snap.signers)


@pytest.mark.parametrize("program", [A, B, C], ids=["a", "b", "c"])
def test_the_old_positions_come_back_with_the_old_chain(w, program):
    s = w.launch(program, w.kept[0])
    s.step()
    assert s.place()[0] == w.pos(w.kept[0])
    w.node.set(w.blocks[:FIRST - 2])
    s.step()
    s.step()
    assert s.f.chain.tip == FIRST - 2
    assert s.place()[:2] == (w.kept[0], {j: "http://%d" % j for j in range(3) if j != w.kept[0]})


# ------------------------------------------------------------------------------- the numbers

def test_a_number_stays_with_its_key_through_two_changes():
    a, b, c, x, y = b"b", b"d", b"f", b"z", b"a"
    s = wire.Seats((a, b, c))
    s.block(1, (a, b, c))
    s.block(5, (b, c, x))                        # x for a
    s.block(9, (y, c, x))                        # y for b
    assert s.keys == (x, y, c)
    s.cut(8)
    assert s.keys == (x, b, c)
    s.cut(4)
    assert s.keys == (a, b, c)
    s.block(5, (y, c, x))                        # two at once: the free numbers in ascending key order
    assert s.keys == (y, x, c)


def test_a_wrong_number_in_the_config_is_said():
    sci = SciState((2, tuple(PKS)))
    peers = {"0": "u0", "2": "u2"}
    seat, line = wire.place(wire.Seats(PKS), sci, 1, PKS[0], {"position": 1, "peers": peers})
    assert seat == (tuple(PKS), 0, {2: "u2"}) and "its number is 0 and the config says 1" in line
    assert "config" not in wire.place(wire.Seats(PKS), sci, 1, PKS[1], {"position": 1, "peers": peers})[1]


def test_a_fetcher_without_a_position_takes_no_message():
    h = wire.sign_headers(wire_params(), KEYS[1][1], 1, 0, "/oracle/records", {})
    assert wire.verified_sender(wire_params(), PKS, None, "/oracle/records", {}, h["X-Goose-From"],
                                h["X-Goose-Wire"]) is None


def wire_params():
    from fetchers.tests.helpers import PARAMS
    return PARAMS
