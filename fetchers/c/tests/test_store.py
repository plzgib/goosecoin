import asyncio

from goose3.state import User

from fetchers.c.recs import get_rec
from fetchers.c.store import Store, sender_key
from fetchers.c.xmlread import Row, code_of
from test_build import P, W, keep, req, state


class FakeChain:
    synced = True

    def __init__(self, tip, S):
        self.tip, self.S = tip, S

    def state(self, h=None):
        return self.S


class FakeFile:
    def __init__(self, users):
        self.users = users


class FX:
    def __init__(self, tmp, tip=100, S=None, users=None):
        self.conf = {"data_dir": str(tmp)}
        self.params = P
        self.chain = FakeChain(tip, S if S is not None else state())
        self.newest = FakeFile(users or {})
        self.knobs = {"made_ahead": 6, "per_sender_queue": 4, "request_life_blocks": 20160}
        self.out, self.events = [], []

    def ev(self, name, **kw):
        self.events.append((name, kw))

    def send_all(self, path, obj):
        self.out.append((path, obj))


def row(n):
    return Row("[%s]" % code_of(W(n).addr), 0, 1)


def run(coro):
    return asyncio.get_event_loop_policy().new_event_loop().run_until_complete(coro)


def drain(st):
    async def go():
        t = asyncio.ensure_future(st.worker())
        await asyncio.sleep(0.05)
        t.cancel()
    asyncio.get_event_loop().run_until_complete(go())


def mk(tmp, **kw):
    loop = asyncio.new_event_loop()
    asyncio.set_event_loop(loop)
    fx = FX(tmp, **kw)
    return fx, Store(fx), loop


def results(fx):
    return [(kw["type"], kw["user_id"], kw["result"], kw["reason"]) for n, kw in fx.events if n == "record"]


def test_intake_checks_and_hold(tmp_path):
    fx, st, loop = mk(tmp_path, users={1: row(1), 2: Row("no code", 0, 1)})
    assert loop.run_until_complete(st.submit("request", b"junk", "1.1.1.1"))["result"] == "refused"
    assert loop.run_until_complete(st.submit("request", req(2, 2).raw, "1.1.1.1"))["reason"] == "code not seen yet"
    assert loop.run_until_complete(st.submit("request", req(3, 3).raw, "1.1.1.1"))["reason"] == "user ID not in the file"
    assert "above the tip" in loop.run_until_complete(st.submit("request", req(1, 1, made=107).raw, "1.1.1.1"))["reason"]
    f = st.submit("request", req(1, 1).raw, "1.1.1.1")
    assert not f.done()                    # the signature check waits in the queue
    loop.run_until_complete(asyncio.wait_for(_serve(st, f), 5))
    assert f.result()["result"] == "taken" and st.counts() == {"requests": 1, "keeps": 0}
    assert fx.out and fx.out[0][0] == "/oracle/records"
    # same bytes again
    assert loop.run_until_complete(st.submit("request", req(1, 1).raw, "1.1.1.1"))["result"] == "known"
    # passed on once
    assert len(fx.out) == 1


async def _serve(st, fut):
    t = asyncio.ensure_future(st.worker())
    try:
        return await fut
    finally:
        t.cancel()


def test_bad_signature_refused(tmp_path):
    fx, st, loop = mk(tmp_path, users={1: row(1)})
    raw = bytearray(req(1, 1).raw)
    raw[100] ^= 1
    f = st.submit("request", bytes(raw), "9.9.9.9")
    assert loop.run_until_complete(_serve(st, f))["reason"] == "bad signature"
    assert st.counts()["requests"] == 0


def test_set_aside_and_taken_when_tip_reaches(tmp_path):
    fx, st, loop = mk(tmp_path, users={1: row(1)})
    f = st.submit("request", req(1, 1, made=104).raw, "1.1.1.1")
    assert loop.run_until_complete(_serve(st, f))["result"] == "set_aside"
    assert st.counts()["requests"] == 0 and st.aside_count() == 1
    fx.chain.tip = 103
    st.on_tip()
    assert st.aside_count() == 1
    fx.chain.tip = 104
    st.on_tip()
    assert st.aside_count() == 0 and st.counts()["requests"] == 1


def test_highest_made_and_tie_breaks(tmp_path):
    fx, st, loop = mk(tmp_path, users={1: row(1)})
    a, b = req(1, 1, made=90), req(1, 1, made=95)
    for r in (a, b):
        loop.run_until_complete(_serve(st, st.submit("request", r.raw, "1.1.1.1")))
    assert st.held["request"][1].made == 95
    r = loop.run_until_complete(_serve(st, st.submit("request", a.raw, "1.1.1.2")))
    assert r["result"] == "known"
    # equal made: agreed 1 first
    plain, agreed = req(1, 1, made=96), req(1, 1, made=96, old=2)
    loop.run_until_complete(_serve(st, st.submit("request", plain.raw, "1.1.1.1")))
    loop.run_until_complete(_serve(st, st.submit("request", agreed.raw, "1.1.1.1")))
    assert st.held["request"][1].agreed == 1
    loop.run_until_complete(_serve(st, st.submit("request", plain.raw, "1.1.1.1")))
    assert st.held["request"][1].agreed == 1


def test_keep_needs_waiting_move_and_is_deleted(tmp_path):
    U = User(9, W(1).addr, 1, move_to=W(3).addr, move_at=500)
    fx, st, loop = mk(tmp_path, S=state([U]))
    assert loop.run_until_complete(st.submit("keep", keep(8, 1).raw, "1.1.1.1"))["reason"] == "user ID does not pay that address"
    assert loop.run_until_complete(st.submit("keep", keep(9, 2).raw, "1.1.1.1"))["reason"] == "user ID does not pay that address"
    r = loop.run_until_complete(_serve(st, st.submit("keep", keep(9, 1).raw, "1.1.1.1")))
    assert r["result"] == "taken"
    # a waiting move that is gone: the keep stays (the user still pays its addr) ...
    fx.chain.S = state([User(9, W(1).addr, 1)])
    st.sweep()
    assert st.counts()["keeps"] == 1
    # ... until the user no longer pays it
    fx.chain.S = state([User(9, W(3).addr, 1)])
    st.sweep()
    assert st.counts()["keeps"] == 0
    r = loop.run_until_complete(st.submit("keep", keep(9, 3).raw, "1.1.1.1"))
    assert r["reason"] == "no waiting move"


def test_request_deleted_when_code_gone_or_old(tmp_path):
    fx, st, loop = mk(tmp_path, users={1: row(1), 2: row(2)})
    loop.run_until_complete(_serve(st, st.submit("request", req(1, 1).raw, "1.1.1.1")))
    loop.run_until_complete(_serve(st, st.submit("request", req(2, 2).raw, "1.1.1.1")))
    fx.newest = FakeFile({1: row(1), 2: Row("code gone", 0, 1)})
    st.sweep()
    assert set(st.held["request"]) == {1}
    fx.chain.tip = 100 + 20160 + P.SNAP_AGE_BLOCKS
    st.sweep()
    assert 1 in st.held["request"]
    fx.chain.tip += 1
    st.sweep()
    assert not st.held["request"]


def test_queue_order_keeps_first_round_robin_newest_first(tmp_path):
    U = [User(i, W(i).addr, 1, move_to=W(50 + i).addr, move_at=500) for i in (1, 2)]
    fx, st, loop = mk(tmp_path, S=state(U), users={10: row(10), 11: row(11), 12: row(12), 13: row(13)})
    recs = []
    futs = []
    # sender A: two requests (10 older, 11 newer); sender B: one request (12); sender A also a keep for user 1
    futs.append(st.submit("request", req(10, 10).raw, "A"))
    futs.append(st.submit("request", req(11, 11).raw, "A"))
    futs.append(st.submit("request", req(12, 12).raw, "B"))
    futs.append(st.submit("keep", keep(1, 1).raw, "A"))
    futs.append(st.submit("keep", keep(2, 2).raw, "B"))
    order = []
    while True:
        nxt = st._next()
        if nxt is None:
            break
        order.append((nxt[0], nxt[1], nxt[2][0].uid))
    assert order == [("keep", "A", 1), ("keep", "B", 2), ("request", "A", 11), ("request", "B", 12), ("request", "A", 10)]


def test_per_sender_limit_drops_oldest(tmp_path):
    fx, st, loop = mk(tmp_path, users={i: row(i) for i in range(10, 17)})
    fs = [st.submit("request", req(i, i).raw, "X") for i in range(10, 16)]
    assert [f.done() for f in fs] == [True, True, False, False, False, False]
    assert fs[0].result()["result"] == "refused"
    # another sender is not affected, and an oracle may hand in many
    assert not st.submit("request", req(16, 16).raw, "Y").done()


def test_disk_roundtrip(tmp_path):
    fx, st, loop = mk(tmp_path, users={1: row(1), 2: row(2)})
    loop.run_until_complete(_serve(st, st.submit("request", req(1, 1).raw, "1.1.1.1")))
    loop.run_until_complete(_serve(st, st.submit("request", req(2, 2, made=105).raw, "1.1.1.1")))
    st.save()
    st2 = Store(fx)
    st2.load()
    assert st2.counts()["requests"] == 1 and st2.aside_count() == 1


def test_sender_key():
    assert sender_key("10.1.2.3") == "10.1.2.3"
    assert sender_key("2001:db8:1:2:3:4:5:6") == sender_key("2001:db8:1:ffff::1")
    assert sender_key("2001:db8:2::1") != sender_key("2001:db8:1::1")
    assert sender_key("::ffff:10.1.2.3") == "10.1.2.3"
