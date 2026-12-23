"""A fetcher keeps few states: those of the last blocks and those a snapshot can be built on. Whatever the chain does,
the states it answers from are the ones of the node's own chain: a reorganisation deeper than the states kept is applied
again from further down, never answered from a missing or a wrong state."""
import asyncio
import types

import pytest

from goose3.difficulty import HeaderChain
from goose3.state import state_root

from fetchers.tests.helpers import GENESIS, PARAMS, conf
from fetchers.tests.test_reorg import FakeNode, served

STEP, AGE, NEAR = 20, 40, 12                     # base_step and SNAP_AGE_BLOCKS here (120 and 240 on a real net)


class A:
    def __init__(self, mp, node, d, **kw):
        from fetchers.a import chainview as CV
        from fetchers.a.fetcher import Fetcher
        mp.setattr(CV, "http_json", lambda url, timeout=10: node.answer(url))
        self.CV, self.f = CV, Fetcher(conf(d, node="http://node", **kw))
        self.v = self.f.chain

    def sync(self):
        self.v.sync()

    def base(self):
        from fetchers.a import core
        return core.pick_base(self.f.params, self.v.tip, self.v.newest_flag(), self.f.knobs)


class B:
    def __init__(self, mp, node, d, **kw):
        from fetchers.b import chainview as CV
        from fetchers.b.oracle import Oracle
        mp.setattr(CV, "net", types.SimpleNamespace(get_json=lambda url, timeout=8: node.answer(url)))
        self.CV, self.f = CV, Oracle(conf(d, node="http://node", **kw))
        self.v = self.f.chain

    def sync(self):
        self.v.sync(self.f.lk)
        assert self.v.error is None

    def base(self):
        return self.v.choose_base(self.f.knobs["base_step"], self.f.knobs["base_depth"])


class C(B):                                      # base() is the same call
    def __init__(self, mp, node, d, **kw):
        from fetchers.c import chainview as CV
        from fetchers.c.core import Fetcher

        async def get_json(url, timeout=10.0):
            return node.answer(url)

        mp.setattr(CV, "get_json", get_json)
        self.CV, self.f = CV, Fetcher(conf(d, node="http://node", **kw))
        self.v = self.f.chain

    def sync(self):
        asyncio.run(self.v.sync())


class StoppingNode(FakeNode):
    """With stop_at set, a download that begins at or below `old` (the tip before the reorganisation) gives no block
    above stop_at although the node's tip is higher."""
    old, stop_at = 0, None

    def answer(self, url):
        a = super().answer(url)
        if "blocks" in a and self.stop_at is not None and a["blocks"][0]["height"] <= self.old:
            a = {"blocks": [b for b in a["blocks"] if b["height"] <= self.stop_at]}
        return a


class Chain:
    """One chain the node can serve: its blocks, and the root of the state after each."""

    def __init__(self, nd):
        self.p, self.blocks, self.g0id = served(nd)
        self.roots = [state_root(nd.p, s) for s in nd.states]


@pytest.fixture(scope="module")
def chains():
    """[(depth, chain)]: each chain replaces the last `depth` blocks of the one before it."""
    from node import Node
    nd = Node({"net": "goosecoin-3-test", "genesis_time": GENESIS, "params_overrides": {"SNAP_AGE_BLOCKS": AGE},
               "miner_secret": 777, "clock": {"v0": GENESIS, "r0": 0, "scale": 0}})
    nd.clock = types.SimpleNamespace(now=lambda: nd.headers.tip_time + 30)       # the target stays an easy one
    for _ in range(150):
        nd.mine_one()
    out = [(0, Chain(nd))]
    for depth in (1, 5, 12, 13, 25, 33, 40, 45, 47, 52, 59, 66, 78, 100, 3, 220):
        nd.reorg(depth, extra=NEAR + 3)
        out.append((depth, Chain(nd)))
    return out


@pytest.fixture(params=[A, B, C], ids=["a", "b", "c"])
def f(request, chains, monkeypatch, tmp_path):
    node = StoppingNode(chains[0][1].blocks, chains[0][1].g0id)
    x = request.param(monkeypatch, node, tmp_path, params_overrides={"SNAP_AGE_BLOCKS": AGE}, knobs={"base_step": STEP})
    x.node, x.applied, real = node, [], x.CV.apply_block_ex

    def apply(*a, **kw):
        out = real(*a, **kw)
        x.applied.append(out[1].height)
        return out

    monkeypatch.setattr(x.CV, "apply_block_ex", apply)
    return x


def right(f, chain):
    """Every state the fetcher can answer from is there, and is the one of the node's chain."""
    v = f.v
    assert v.id_at(v.tip) == (bytes.fromhex(chain.blocks[v.tip - 1]["id"]) if v.tip else bytes.fromhex(chain.g0id))
    for h in {v.tip} | {b for b in range(0, v.tip + 1, STEP) if v.tip - b < AGE}:
        assert h in v.states, "no state at %d with the tip at %d" % (h, v.tip)
    for h, s in v.states.items():
        assert state_root(f.f.params, s) == chain.roots[h]
    assert f.base() is None or f.base() in v.states


def few(f):
    return len(f.v.states) <= 1 + NEAR + 2 * AGE // STEP


def test_few_states_and_all_those_a_snapshot_needs(f, chains):
    c = chains[0][1]
    for n in [*range(1, 60), *range(60, 150, 7), 150]:
        f.node.set(c.blocks[:n])
        f.sync()
        assert f.v.tip == n and f.v.synced
        right(f, c)
        assert few(f), "%d states kept" % len(f.v.states)
    assert len(f.applied) == 150                 # and following the chain applies each block once


def test_reorganisations_of_any_depth(f, chains):
    old = 0
    for depth, c in chains:
        f.node.set(c.blocks)
        f.applied.clear()
        f.sync()
        assert f.v.tip == len(c.blocks) and f.v.synced
        right(f, c)
        assert few(f)
        if depth:
            common, first = old - depth, f.applied[0]
            if depth <= NEAR:
                assert first == common + 1       # an ordinary one replays nothing twice
            elif depth <= AGE:
                assert common - STEP < first - 1 <= common           # from the multiple of base_step below it
            assert f.applied == list(range(first, len(c.blocks) + 1))
        old = len(c.blocks)


@pytest.mark.parametrize("depth", [33, 47, 59, 100, 220])             # 59: the state there is kept, but not one it needs
def test_a_deep_reorganisation_that_stops_part_way(f, chains, depth):
    n = [d for d, _ in chains].index(depth)
    before, c = chains[n - 1][1], chains[n][1]
    f.node.set(before.blocks)
    f.sync()
    f.node.old = len(before.blocks)
    common = f.node.old - depth
    f.node.set(c.blocks)
    for stop in (0, common - 2, common, common + 5):
        f.node.stop_at = stop
        f.sync()
        assert f.v.tip <= max(stop, common) and not f.v.synced           # it lags, and says so
        right(f, c)
    f.node.stop_at = None
    f.sync()
    assert f.v.tip == len(c.blocks) and f.v.synced
    right(f, c)


def test_a_view_that_goes_back(f, chains):
    c = chains[0][1]
    for n in (150, 147, 150, 131, 150, 105, 150, 85, 150, 70, 150, 20, 150, 3, 1, 150):
        f.node.set(c.blocks[:n])
        f.sync()
        assert f.v.tip == n and f.v.synced
        right(f, c)
        assert few(f)


# ------------------------------------------------------------------ with the numbers of a real net

KINDS = pytest.mark.parametrize("kind", [A, B, C], ids=["a", "b", "c"])


@KINDS
def test_at_most_17_states_with_the_real_numbers(kind, monkeypatch, tmp_path):
    ids = [HeaderChain(PARAMS).id_at(0)] + [b"%032d" % h for h in range(1, 1201)]
    blocks = [{"height": h, "id": ids[h].hex(), "prev": ids[h - 1].hex(), "hex": (b"%d" % h).hex()}
              for h in range(1, 1201)]
    f = kind(monkeypatch, FakeNode(blocks, ids[0].hex()), tmp_path)
    science, most = f.v.states[0].sci, []

    def apply(p, old, parent, raw, **kw):
        h = int(raw)
        most.append(len(f.v.states))
        hdr = types.SimpleNamespace(height=h, time=GENESIS + 30 * h, target_int=p.START_TARGET)
        return types.SimpleNamespace(sci=science), hdr, ids[h]

    monkeypatch.setattr(f.CV, "apply_block_ex", apply)
    monkeypatch.setattr(getattr(f.CV, "gblock", f.CV), "decode_block",
                        lambda p, raw: (None, types.SimpleNamespace(snapshots=[])))
    f.sync()
    assert f.v.tip == 1200 and max(most) <= 17
    assert sorted(f.v.states) == [840, 960, 1080, *range(1188, 1201)]


def turn_of(f):
    """(tip_at, turn): tip_at(h, kept) puts the copy at height h with the states at `kept`, and turn() does one step of
    this fetcher's turn to propose and gives the base height it holds after it."""
    kind, x, genesis = type(f), f.f, f.v.states[0]

    def tip_at(h, kept):
        setattr(f.v, "headers" if kind is B else "hc", HeaderChain.synthetic(PARAMS, h))
        f.v.states = {k: genesis for k in (*kept, h)}

    export, now = 1800014400, x.clock.now()      # position 0 has turn 0 of this export
    if kind is A:
        from fetchers.a.fetcher import FileData
        x.files[export], x.newest_export = FileData(export, bytes(32), {}, 0, now), export
        x.out.post = lambda *a, **kw: None

        def turn():
            f.v._pub()
            x.refresh_idx()
            x.proposer_tick(now, True)
            return x.pt.base
    elif kind is B:
        pt = {"base": None, "base_id": None}

        def turn():
            return x._base_for(pt)
    else:
        from fetchers.c.core import Copy, ExportFile, ProposerTurn
        x.newest = ExportFile(export, bytes(32), {}, 0, now, now)
        x.pturn = ProposerTurn(export, 0, Copy("proposer", 0, export, 0, now, {}))
        x.send_to = lambda *a, **kw: None

        def turn():
            x.proposer_work()
            return x.pturn.base
    return tip_at, turn


@KINDS
def test_a_turn_whose_base_is_no_longer_kept_takes_the_new_one(kind, monkeypatch, tmp_path):
    """The copy catches up by many blocks within one turn of proposing."""
    tip_at, turn = turn_of(kind(monkeypatch, None, tmp_path))
    tip_at(500, (360, 480))
    assert turn() == 480
    tip_at(1200, (840, 960, 1080))
    assert turn() == 1080


@KINDS
def test_a_turn_waits_while_the_state_of_its_base_is_not_there(kind, monkeypatch, tmp_path):
    """Settings can put the base further below the tip than the states that are sure to be kept."""
    tip_at, turn = turn_of(kind(monkeypatch, None, tmp_path))
    tip_at(1200, (840, 960))
    assert turn() is None
    tip_at(1212, (960, 1080, 1200))
    assert turn() == 1200


@KINDS
def test_going_back_looks_only_at_the_states_kept(kind, monkeypatch, tmp_path):
    """On a long chain with no state to go on from it starts again at once, whatever the height."""
    f = kind(monkeypatch, None, tmp_path)
    looks = []

    class States(dict):
        def __contains__(self, h):
            looks.append(h)
            return super().__contains__(h)

    setattr(f.v, "headers" if kind is B else "hc", HeaderChain.synthetic(PARAMS, 100_000))
    f.v.states = States({h: f.v.states[0] for h in (99_990, 100_000)})
    getattr(f.v, {A: "truncate", B: "_rollback", C: "_cut"}[kind])(99_995)
    assert f.v.tip == 0 and list(f.v.states) == [0]
    assert len(looks) < 100
