"""08 §10.3: a held keep record is deleted only when the fetcher's copy of the chain has caught up and shows that the
user really pays another address. A copy that is short for a while (a restart, a sync that stops part way, a reset,
a node that is itself syncing again) does not show the link yet, and must not cost the owner the keep. The same for
a record that was set aside: a keep waits for that copy, a request for the first file after a restart."""
import asyncio
import gzip
import json
import socket
import time
import types

import pytest

from goose3.chain import Wallet
from goose3.records import sign_keep, sign_request
from goose3.state import SciState, State, User, ZERO32

from fetchers.c.xmlread import code_of
from fetchers.tests.helpers import PKS, conf
from fetchers.tests.test_reorg import FakeNode, chain, mined, served

UID, LINKED, MOVED = 7, 10, 30                   # the user's link is in block 10; a real move is in block 30
NEW_SET = 20                                     # the height a new oracle set is in force from
OWNER, OTHER = Wallet.from_int(5001), Wallet.from_int(5002)


class StoppingNode(FakeNode):
    """A node that, with stop_at set, gives no block above that height although its tip is higher."""
    stop_at = None

    def answer(self, url):
        a = super().answer(url)
        if "blocks" in a and self.stop_at is not None:
            a = {"blocks": [b for b in a["blocks"] if b["height"] <= self.stop_at]}
        return a


@pytest.fixture(scope="module")
def chains():
    nd = mined(40, 777)
    p, a, g = served(nd)
    nd.reorg(5, extra=5)
    _, near, _ = served(nd)                      # 45 blocks, parts from chain a after block 35
    _, b, _ = chain(45, 778)                     # parts from chain a at the first block
    assert near[34] == a[34] and near[35]["id"] != a[35]["id"]
    return p, a, b, near, g


def show_user(monkeypatch, CV, w):
    """The real apply_block_ex on the real blocks; the states it gives also show the test's user, as w says."""
    real_apply, real_of = CV.apply_block_ex, {}

    def apply(p, old, parent, blk, **kw):
        ns, hdr, bid = real_apply(p, real_of.get(id(old), (old, old))[0], parent, blk, **kw)
        if hdr.height < w.linked:
            users = []
        elif w.moved and hdr.height >= MOVED:
            users = [User(UID, OTHER.addr, MOVED, ZERO32, 0, 5, 79, 9, 0)]
        else:
            users = [User(UID, OWNER.addr, w.linked, OTHER.addr, 400, 5, 79, 9, 0)]
        oracles = w.old_set if w.old_set and hdr.height < NEW_SET else ns.sci.oracles
        shown = State.from_accounts({}, sci=SciState(oracles, users=users))
        real_of[id(shown)] = (ns, shown)         # shown is kept, so its id stays its own
        return shown, hdr, bid

    monkeypatch.setattr(CV, "apply_block_ex", apply)


class A:
    def __init__(self, mp, node, d):
        from fetchers.a import chainview as CV
        from fetchers.a.fetcher import Fetcher
        mp.setattr(CV, "http_json", lambda url, timeout=10: node.answer(url))
        mp.setattr(CV.ChainView, "KEEP", 10)
        self.f = Fetcher(conf(d, node="http://node"))
        self.f.next_fetch = float("inf")

    def step(self):
        self.f._next_poll = 0
        self.f.tick()

    def hold(self, raw):
        st = self.f.store
        st.submit("keep", raw, "1.1.1.1")
        st._work(st._next())
        st.save()

    def keeps(self):
        return set(self.f.store.keep)

    def submit(self, kind, raw):
        st = self.f.store
        res = st.submit(kind, raw, "1.1.1.1")[0]
        if res == "queued":
            st._work(st._next())
        st.save()

    def held(self, kind):
        return set(self.f.store.req if kind == "request" else self.f.store.keep)

    def aside(self, kind):
        return set(self.f.store.aside_req if kind == "request" else self.f.store.aside_keep)

    def file(self, users):
        from fetchers.a.fetcher import FileData
        self.f.files[1], self.f.newest_export = FileData(1, b"", users, 0, float("inf")), 1
        self.f.store.maintain()                  # as do_fetch does

    def stop(self):
        pass


class B:
    def __init__(self, mp, node, d):
        from fetchers.b import chainview as CV
        from fetchers.b.oracle import Oracle
        mp.setattr(CV, "net", types.SimpleNamespace(get_json=lambda url, timeout=8: node.answer(url)))
        self.f = Oracle(conf(d, node="http://node"))
        self.f.chain.keep = 10
        self.f.store.load()

    def step(self):
        self.f.chain.sync(self.f.lk)
        self.f.tick()
        self.f.store.save(force=True)

    def hold(self, raw):
        assert self.f.store.process("keep", raw, "1.1.1.1")[0] == "taken"
        self.f.store.save(force=True)

    def keeps(self):
        return set(self.f.store.keep)

    def submit(self, kind, raw):
        self.f.store.process(kind, raw, "1.1.1.1")
        self.f.store.save(force=True)

    def work(self):
        """What the worker thread does with the records that a sweep handed back."""
        st = self.f.store
        while (item := st._next()) is not None:
            st.process(item.kind, item.raw, item.sender)
        st.save(force=True)

    def held(self, kind):
        self.work()
        return set(self.f.store.req if kind == "request" else self.f.store.keep)

    def aside(self, kind):
        self.work()
        return set(self.f.store.aside_req if kind == "request" else self.f.store.aside_keep)

    def file(self, users):
        from fetchers.b.oracle import FileInfo
        self.f.files[1], self.f.newest = FileInfo(1, b"", 0, users, float("inf"), 0), 1
        self.f.tick()

    def stop(self):
        pass


class C:
    """Through the real run(), so that its own start and its own chain_loop are used."""

    def __init__(self, mp, node, d):
        from fetchers.c import chainview as CV
        from fetchers.c.core import Fetcher

        async def get_json(url, timeout=10.0):
            return node.answer(url)

        mp.setattr(CV, "get_json", get_json)
        mp.setattr(CV.ChainView, "KEEP_STATES", 10)
        self.loop = asyncio.new_event_loop()
        asyncio.set_event_loop(self.loop)
        with socket.create_server(("127.0.0.1", 0)) as s:
            self.port = s.getsockname()[1]
        self.f = Fetcher(conf(d, node="http://node", listen="127.0.0.1:%d" % self.port))
        self.passes, sync = 0, self.f.chain.sync

        async def counted():
            try:
                return await sync()
            finally:
                self.passes += 1

        self.f.chain.sync = counted
        self.task = self.loop.create_task(self.f.run())

    def step(self):
        """Two more whole passes of the start loop or chain_loop, however long the blocks take."""
        async def go():
            end, limit = self.passes + 2, time.monotonic() + 60
            while self.passes < end and not self.task.done():
                assert time.monotonic() < limit
                await asyncio.sleep(0.02)
        self.loop.run_until_complete(go())
        if self.task.done():
            self.task.result()

    def ask(self, method, path, obj=None):
        """(status, answer) of one real request to the fetcher's port."""
        from fetchers.c.net import http
        st, _, raw = self.loop.run_until_complete(
            http(method, "http://127.0.0.1:%d%s" % (self.port, path), None if obj is None else json.dumps(obj).encode()))
        return st, json.loads(raw)

    def hold(self, raw):
        async def go():
            return await self.f.store.submit("keep", raw, "1.1.1.1")
        assert self.loop.run_until_complete(go())["result"] == "taken"
        self.f.store.save()

    def keeps(self):
        """What is held; before run() has read the records, what is on disk."""
        if self.f.started:
            return set(self.f.store.held["keep"])
        from fetchers.c.store import Store
        st = Store(self.f)
        st.load()
        return set(st.held["keep"])

    def submit(self, kind, raw):
        async def go():
            return await self.f.store.submit(kind, raw, "1.1.1.1")
        self.loop.run_until_complete(go())
        self.f.store.save()

    def held(self, kind):
        return set(self.f.store.held[kind])

    def aside(self, kind):
        return set(self.f.store.aside[kind])

    def file(self, users):
        from fetchers.c import core
        when = {"last-modified": "Thu, 01 Jan 1970 00:00:01 GMT"}
        rows = "".join("<user><id>%d</id><name>%s</name><total_credit>0</total_credit></user>" % (u, row[0])
                       for u, row in users.items())

        async def http(method, url, **kw):
            if url.endswith("tables.xml"):
                return 200, when, b"<tables><update_time>1</update_time></tables>"
            return 200, when, gzip.compress(("<users>%s</users>" % rows).encode())

        with pytest.MonkeyPatch.context() as mp:
            mp.setattr(core, "http", http)
            self.loop.run_until_complete(self.f.files_once())
        assert self.f.newest is not None

    def stop(self):
        for t in asyncio.all_tasks(self.loop):
            t.cancel()
        self.loop.run_until_complete(asyncio.sleep(0.01))
        self.loop.close()


@pytest.fixture(params=[A, B, C], ids=["a", "b", "c"])
def world(request, chains, monkeypatch, tmp_path):
    """start() gives a fresh process of the fetcher on the same data folder."""
    p, a, b, near, g = chains
    node = StoppingNode(a, g)
    running = []

    def stop():
        while running:
            running.pop().stop()

    def start():
        stop()
        with_user = pytest.MonkeyPatch()
        undo.append(with_user)
        CV = __import__("fetchers.%s.chainview" % request.param.__name__.lower(), fromlist=["x"])
        show_user(with_user, CV, w)
        running.append(request.param(monkeypatch, node, tmp_path))
        return running[-1]

    undo = []
    w = types.SimpleNamespace(p=p, a=a, b=b, near=near, node=node, start=start,
                              linked=LINKED, moved=False, old_set=None)
    yield w
    stop()
    for m in reversed(undo):
        m.undo()


def held_then_gone(w):
    """A fetcher that followed the whole chain, took the owner's keep and then stopped."""
    f = w.start()
    f.step()
    assert f.f.chain.tip == 40
    f.hold(sign_keep(w.p, UID, OWNER.addr, 40, OWNER.pk, OWNER.sk).encode())
    f.step()
    assert f.keeps() == {UID}
    return f


def test_kept_at_the_first_block_and_part_way_after_a_restart(world):
    held_then_gone(world)
    world.node.stop_at = 0
    f = world.start()
    f.step()
    assert f.f.chain.tip == 0 and f.keeps() == {UID}
    world.node.stop_at = 5
    f.step()
    assert f.f.chain.tip == 5 and f.keeps() == {UID}
    world.node.stop_at = None
    f.step()
    assert f.f.chain.tip == 40 and f.keeps() == {UID}


def test_kept_through_a_reset(world):
    f = held_then_gone(world)
    world.node.set(world.b[:35])                 # deeper than the states kept: back to the first block
    world.node.stop_at = 5
    f.step()
    assert f.f.chain.tip == 5 and f.keeps() == {UID}
    world.node.set(world.b)
    world.node.stop_at = None
    f.step()
    assert f.f.chain.tip == 45 and f.keeps() == {UID}


def test_kept_while_the_node_itself_syncs_again_after_a_restart(world):
    held_then_gone(world)
    world.node.set(world.a[:5])                  # the copy is at the node's tip, and both are short
    f = world.start()
    f.step()
    assert f.f.chain.tip == 5 and f.keeps() == {UID}
    f = world.start()                            # and once more: the height seen before is still known
    f.step()
    assert f.f.chain.tip == 5 and f.keeps() == {UID}
    world.node.set(world.a)
    f.step()
    assert f.f.chain.tip == 40 and f.keeps() == {UID}


def test_deleted_once_caught_up_when_the_user_really_moved(world):
    held_then_gone(world)
    world.node.set(world.b)                      # on this chain the move went through in block 30
    world.moved = True
    world.node.stop_at = 5
    f = world.start()
    f.step()
    assert f.f.chain.tip == 5 and f.keeps() == {UID}
    world.node.stop_at = None
    f.step()
    assert f.f.chain.tip == 45 and f.keeps() == set()


@pytest.mark.parametrize("fork", ["near", "b"])
def test_kept_on_another_chain_until_it_shows_the_link(world, fork):
    world.linked = 37 if fork == "near" else LINKED
    f = held_then_gone(world)                    # still running, and caught up
    world.linked = 43                            # on the other chain the link comes later
    world.node.set(getattr(world, fork))         # near: cut back to block 35; b: back to the first block
    world.node.stop_at = 42                      # higher than ever before, below the node's tip
    f.step()
    assert f.f.chain.tip == 42 and f.keeps() == {UID}
    world.node.stop_at = None
    f.step()
    assert f.f.chain.tip == 45 and f.keeps() == {UID}


def test_kept_when_the_node_starts_over_and_then_takes_another_chain(world):
    f = held_then_gone(world)
    world.node.set(world.a[:5])                  # a block the copy holds, older than the states kept
    world.node.stop_at = 3
    f.step()
    assert f.f.chain.tip < 5 and not f.f.chain.synced and f.keeps() == {UID}
    world.linked = 43
    world.node.set(world.b)
    world.node.stop_at = 42
    f.step()
    assert f.f.chain.tip == 42 and f.keeps() == {UID}
    world.node.stop_at = None
    f.step()
    assert f.f.chain.tip == 45 and f.keeps() == {UID}


@pytest.mark.parametrize("world", [C], indirect=True, ids=["c"])
def test_c_starts_only_when_caught_up(world):
    held_then_gone(world)
    world.old_set = (2, (PKS[1], PKS[2], OTHER.pk))      # this fetcher's key comes in with the new set
    world.node.stop_at = 5
    f = world.start()
    f.step()                                     # raises if run() has ended
    assert f.f.chain.tip == 5 and not f.f.store.held["keep"]
    world.node.stop_at = None
    f.step()
    assert f.f.chain.tip == 40 and set(f.f.store.held["keep"]) == {UID}


@pytest.mark.parametrize("world", [C], indirect=True, ids=["c"])
def test_c_answers_only_status_until_caught_up(world, capsys):
    real = world.node.answer

    def away(url):
        raise OSError("the node does not answer")

    world.node.answer = away
    f = world.start()
    f.step()
    st, a = f.ask("GET", "/status")
    assert (st, a["position"], a["tip"]) == (200, 0, 0)
    world.node.answer, world.node.stop_at = real, 5
    f.step()
    st, a = f.ask("GET", "/status")
    assert (st, a["tip"]) == (200, 5)
    assert "height 5" in capsys.readouterr().out             # the operator sees that it moves
    rec = {"type": "keep", "hex": keep(world, 40).hex()}
    for method, path in (("POST", "/submit"), ("POST", "/oracle/proposal"), ("POST", "/oracle/snapshot"), ("GET", "/x")):
        assert f.ask(method, path, rec if method == "POST" else None)[0] == 503
    world.node.stop_at = None
    f.step()
    assert f.ask("GET", "/status")[1]["tip"] == 40
    assert f.keeps() == set()
    st, a = f.ask("POST", "/submit", rec)
    assert st == 200 and a["result"] == "taken" and f.keeps() == {UID}


@pytest.mark.parametrize("world", [C], indirect=True, ids=["c"])
def test_c_answers_status_while_it_applies_a_batch_of_blocks(world):
    f, tips = world.start(), []
    while not f.f.started and not f.task.done():
        try:
            tips.append(f.ask("GET", "/status")[1]["tip"])
        except ConnectionRefusedError:                        # the port is not open yet
            pass
    assert any(0 < t < 40 for t in tips)                      # 40 blocks come in one answer


def test_kept_at_the_first_start_with_a_file_that_has_no_highest(world):
    """A records file of 1.0.3, and a node that is itself short at that start."""
    path = held_then_gone(world).f.store.path
    d = json.load(open(path))
    del (d[0] if isinstance(d, list) else d)["highest"]
    json.dump(d, open(path, "w"))
    world.node.set(world.a[:5])
    f = world.start()
    f.step()
    assert f.f.chain.tip == 5 and f.f.chain.synced and f.keeps() == {UID}
    world.node.set(world.a)
    f.step()
    assert f.f.chain.tip == 40 and f.keeps() == {UID}


@pytest.mark.parametrize("restart", [True, False], ids=["restarted", "running"])
def test_deleted_when_only_the_nodes_tip_shows_that_it_is_caught_up(world, restart):
    f = held_then_gone(world)
    world.moved = True
    world.node.set(world.b)
    world.node.stop_at = 44                      # one block short of the node's tip
    if restart:
        f = world.start()
    f.step()
    assert f.f.chain.tip == 44 and f.keeps() == {UID}
    world.node.stop_at = None
    world.node.set(world.b[:44])                 # the node's tip is now the block held: no new block comes
    f.step()
    assert f.f.chain.tip == 44 and f.keeps() == set()


# ---------------------------------------------------------------- records that were set aside

def keep(w, made):
    return sign_keep(w.p, UID, OWNER.addr, made, OWNER.pk, OWNER.sk).encode()


def request(w, made):
    return sign_request(w.p, UID, OTHER.addr, made, OTHER.pk, OTHER.sk).encode()


FILE = {UID: ("goose [%s]" % code_of(OTHER.addr), 0, 0)}


def test_a_keep_set_aside_waits_for_the_chain_too(world):
    f = world.start()
    f.step()
    f.submit("keep", keep(world, 42))            # the wallet is two blocks ahead
    assert f.aside("keep") == {UID} and f.held("keep") == set()
    world.linked = 44                            # on the other chain the link comes later
    world.node.set(world.near)
    world.node.stop_at = 43
    f.step()
    assert f.f.chain.tip == 43 and f.aside("keep") == {UID} and f.held("keep") == set()
    world.node.stop_at = None
    f.step()
    assert f.f.chain.tip == 45 and f.aside("keep") == set() and f.held("keep") == {UID}


def test_a_keep_set_aside_is_refused_once_caught_up(world):
    f = world.start()
    f.step()
    f.submit("keep", keep(world, 42))
    world.moved = True
    world.node.set(world.b)
    f.step()
    assert f.f.chain.tip == 45 and f.aside("keep") == set() and f.held("keep") == set()


def test_a_keep_set_aside_is_taken_at_once_when_the_copy_shows_the_link(world):
    """Waiting longer than needed would leave the keep out of a build: the fetcher would then sign more."""
    f = world.start()
    f.step()
    f.submit("keep", keep(world, 42))
    world.node.set(world.near)
    world.node.stop_at = 43
    f.step()
    assert f.f.chain.tip == 43 and not f.f.chain.synced and f.held("keep") == {UID}


def test_a_keep_that_waits_can_still_be_handed_in_again(world):
    f = world.start()
    f.step()
    f.submit("keep", keep(world, 42))
    world.linked = 44
    world.node.set(world.near)
    world.node.stop_at = 43
    f.step()
    assert f.held("keep") == set()
    if isinstance(f, C):                         # the copy moves on, and nothing has looked at the records since
        world.node.stop_at = None
        f.loop.run_until_complete(f.f.chain.sync())
    else:
        world.node.stop_at = None
        f.f.chain.sync(*([f.f.lk] if isinstance(f, B) else []))
    f.submit("keep", keep(world, 42))
    assert f.held("keep") == {UID}


def set_aside_request(w, made=42):
    """A fetcher with a file sets a request aside; the node then gets five more blocks."""
    w.node.set(w.near[:40])
    f = w.start()
    f.step()
    f.file(FILE)
    f.submit("request", request(w, made))
    assert f.aside("request") == {UID}
    w.node.set(w.near)


def test_a_request_set_aside_waits_for_the_first_file_after_a_restart(world):
    set_aside_request(world)
    f = world.start()
    f.step()
    if isinstance(f, C):
        f.f.on_tip()                             # a block comes before the first file
    assert f.f.chain.tip == 45 and f.aside("request") == {UID} and f.held("request") == set()
    f.file(FILE)
    assert f.aside("request") == set() and f.held("request") == {UID}


def test_a_request_set_aside_is_refused_when_the_file_does_not_show_its_code(world):
    set_aside_request(world)
    f = world.start()
    f.step()
    f.file({UID: ("goose", 0, 0)})
    assert f.aside("request") == set() and f.held("request") == set()


def test_a_request_set_aside_does_not_outlive_a_held_one(world):
    set_aside_request(world)
    f = world.start()
    f.f.knobs["request_life_blocks"] = 2 - world.p.SNAP_AGE_BLOCKS      # over at height 45
    f.step()
    if isinstance(f, C):
        f.f.on_tip()
    assert f.f.chain.tip == 45 and f.aside("request") == set() and f.held("request") == set()


# ---------------------------------------------------------------- the start of B, and the saved height

def start_b(mp, f, node, on_sleep):
    """B's real start(), without its threads; on_sleep runs each time start() waits."""
    from fetchers.b import oracle as O
    mp.setattr(O, "net", types.SimpleNamespace(get_json=lambda url, timeout=8: node.answer(url)))
    mp.setattr(O, "time", types.SimpleNamespace(time=O.time.time, sleep=on_sleep))
    mp.setattr(O, "threading", types.SimpleNamespace(Thread=lambda **kw: types.SimpleNamespace(start=lambda: None)))
    f.f.start()


@pytest.mark.parametrize("world", [B], indirect=True, ids=["b"])
def test_b_starts_only_when_caught_up(world, monkeypatch):
    world.old_set = (2, (PKS[1], PKS[2], OTHER.pk))      # this fetcher's key comes in with the new set
    world.node.stop_at = 5
    f = world.start()

    def more(seconds):
        world.node.stop_at = None

    start_b(monkeypatch, f, world.node, more)    # must not go on with the state of block 5
    assert f.f.chain.tip == 40 and f.f.chain.synced and f.f.pos == 0


@pytest.mark.parametrize("world", [B], indirect=True, ids=["b"])
def test_b_waits_through_a_failed_answer_of_the_node(world, monkeypatch):
    world.old_set = (2, (PKS[1], PKS[2], OTHER.pk))
    world.node.stop_at = 5
    f = world.start()
    real, waits = world.node.answer, []

    def wait(seconds):
        waits.append(seconds)
        away = 1 <= len(waits) <= 20                         # it answers up to block 5, is away, and is back
        world.node.answer = (lambda url: None) if away else real
        world.node.stop_at = None

    start_b(monkeypatch, f, world.node, wait)    # must not go on with the state of block 5
    assert f.f.chain.tip == 40 and f.f.chain.synced and len(waits) == 21 and f.f.pos == 0


@pytest.mark.parametrize("world", [B], indirect=True, ids=["b"])
def test_b_does_not_wait_for_ever_for_a_node_that_stops_answering(world, monkeypatch):
    f = world.start()
    real, asked, waits = world.node.answer, [], []

    def answer(url):
        asked.append(url)
        return real(url) if len(asked) <= 2 else None      # two looks at the tip, then nothing

    def wait(seconds):
        waits.append(seconds)
        assert len(waits) < 100, "start() goes round for ever"

    monkeypatch.setattr(world.node, "answer", answer)
    start_b(monkeypatch, f, world.node, wait)
    assert f.f.chain.tip == 0 and not f.f.chain.synced


def stuck_after_block_5(w, how):
    """The node answers, but no copy gets above block 5."""
    if how == "no blocks":
        w.node.stop_at = 5
        return
    blocks = list(w.a)
    blocks[5] = dict(blocks[5], **({"hex": "00"} if how == "bad block" else {"prev": "11" * 32}))
    w.node.set(blocks)


def chain_errors(mp, f, name):
    """The errors about the chain that the fetcher logs from now on."""
    real, seen = getattr(f.f, name), []

    def log(ev, **kw):
        if ev == "error" and kw.get("where") == "chain":
            seen.append(kw["what"])
        real(ev, **kw)

    mp.setattr(f.f, name, log)
    return seen


@pytest.mark.parametrize("how", ["bad block", "no blocks", "no common block"])
@pytest.mark.parametrize("world", [B], indirect=True, ids=["b"])
def test_b_says_why_and_goes_on_when_the_copy_is_stuck(world, monkeypatch, how):
    world.old_set = (2, (PKS[1], PKS[2], OTHER.pk))
    stuck_after_block_5(world, how)
    f = world.start()
    seen, waits = chain_errors(monkeypatch, f, "log"), []

    def wait(seconds):
        waits.append(seconds)
        assert len(waits) < 100, "start() goes round for ever"

    start_b(monkeypatch, f, world.node, wait)    # its key is not in the list of block 5: it waits for one that has it
    assert f.f.chain.tip == 5 and len(seen) == 1 and f.f.pos is None


@pytest.mark.parametrize("world", [B], indirect=True, ids=["b"])
def test_b_start_ends_when_told_to_stop(world, monkeypatch):
    f = world.start()
    monkeypatch.setattr(world.node, "answer", lambda url: None)
    waits = []

    def wait(seconds):
        waits.append(seconds)
        assert len(waits) < 5, "start() does not look at stop"
        f.f.stop = True

    start_b(monkeypatch, f, world.node, wait)
    assert len(waits) == 1


@pytest.mark.parametrize("how", ["bad block", "no blocks"])
@pytest.mark.parametrize("world", [C], indirect=True, ids=["c"])
def test_c_says_once_why_its_start_is_stuck(world, monkeypatch, how):
    stuck_after_block_5(world, how)
    f = world.start()
    seen = chain_errors(monkeypatch, f, "ev")
    f.step()
    f.step()
    assert f.f.chain.tip == 5 and len(seen) == 1
    world.node.stop_at = None
    world.node.set(world.a)
    f.step()
    assert f.f.chain.tip == 40 and f.f.chain.synced


@pytest.mark.parametrize("bad", [None, "40", 40.5, -1, True])
def test_a_damaged_highest_counts_as_none(world, bad):
    path = held_then_gone(world).f.store.path
    d = json.load(open(path))
    (d[0] if isinstance(d, list) else d)["highest"] = bad
    json.dump(d, open(path, "w"))
    f = world.start()
    if isinstance(f, C):
        f.f.store.load()                         # run() reads them only once caught up; A and B have read them
    assert type(f.f.store.highest) is int and f.f.store.highest == 0
    f.step()
    assert f.keeps() == {UID} and f.f.store.highest == 40
