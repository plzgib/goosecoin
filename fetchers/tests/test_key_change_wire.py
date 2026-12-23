"""What the fetchers say to each other while the oracle list changes: the places a fetcher keeps for the others, the
size it lets them send, what waits to be sent and what waits to be read. All of it goes by the oracle's key. Here
the first oracle is replaced by one whose key comes last, so every position names another oracle afterwards."""
import asyncio
import json
import sys
import time

import pytest

from goose3 import crypto

from fetchers import wire
from fetchers.tests.helpers import KEYS, PARAMS, PKS, raw_post
from fetchers.tests.test_fair_places import _Peer, _sender, _wait
from fetchers.tests.test_key_change import FIRST, A, B, C, World, w  # noqa: F401  (w is a fixture)

REC = "/oracle/records"
BIG = {"records": [], "x": "x" * wire.MAX_SUBMIT_BODY}
ALL = pytest.mark.parametrize("program", [A, B, C], ids=["a", "b", "c"])


@pytest.fixture(scope="module")
def chains():
    return World(0, 2)                           # the kept ones go from 1 and 2 to 0 and 1, the new one is 2


def before(w, s):
    w.node.set(w.blocks[:FIRST - 2])
    s.step()


def after(w, s):
    w.node.set(w.blocks)
    s.step()


def signed_by(w, sk, frm, to, path=REC, obj=None, keys=None):
    return wire.sign_headers(w.p, sk, frm, to, path, {"records": []} if obj is None else obj, keys)


def new_sk(w):
    return crypto.wallet_keys(w.secret)[1]


# ------------------------------------------------------------------------------- the front door

@ALL
def test_the_places_of_an_oracle_stay_with_its_key(w, program):
    s = w.launch(program, 1)
    door = wire.Door({}, s.f.head_peer)

    def places(sk, frm, to, n, keys=None):
        h = signed_by(w, sk, frm, to, keys=keys)
        return [p for p in [door.enter(REC, h.get, "192.0.2.1") for _ in range(n)] if p and p.peer]

    before(w, s)
    assert s.place()[0] == 1
    held = places(KEYS[2][1], 2, 1, 99)
    assert len(held) == wire.PEER_PLACES and all(door.large(p, len(BIG["x"]) + 1) for p in held[:wire.LARGE_EACH])
    assert not door.large(held[-1], len(BIG["x"]) + 1)
    assert places(new_sk(w), 2, 1, 1) == []      # not in the list yet: a visitor like any other
    after(w, s)
    assert s.place()[0] == 0
    got = places(new_sk(w), 2, 0, 99, w.keys)            # it has the position now that all those places were taken for
    assert len(got) == wire.PEER_PLACES and door.large(got[0], len(BIG["x"]) + 1)
    assert places(KEYS[2][1], 1, 0, 1, w.keys) == []     # and the one that moved has no more than its own
    door.leave(held[0])
    assert len(places(KEYS[2][1], 1, 0, 9, w.keys)) == 1
    for keys in (None, w.keys):
        assert places(KEYS[0][1], 0, 1, 1, keys) == places(KEYS[2][1], 2, 1, 1, keys) == []      # the old list is over


@pytest.mark.parametrize("gone,slot", [(1, 1), (0, 1)], ids=["none-moves", "one-moves"])
@ALL
def test_a_message_of_the_old_list_counts_for_nothing_under_the_new_one(program, gone, slot, monkeypatch, tmp_path):
    """The oracle that left keeps what oracle 2 sent it. Oracle 2 has the same position in both lists, and another
    fetcher now sits where that message went: its places for oracle 2 are only for what 2 sends it."""
    w = World(gone, slot)
    at = next(n for n in range(3) if w.pos(n) == gone)       # the number of the fetcher that sits there now
    assert w.pos(2) == 2 != at
    w.node.set(w.blocks)
    s = program(w, at, tmp_path / str(at), monkeypatch, w.secret if at == gone else None)
    try:
        s.step()
        assert s.place()[0] == gone
        door = wire.Door({}, s.f.head_peer)
        old, now = signed_by(w, KEYS[2][1], 2, gone), signed_by(w, KEYS[2][1], 2, gone, keys=w.keys)
        assert s.f.head_peer(REC, old.get) is None and s.f.head_peer(REC, now.get) == PKS[2]
        for _ in range(99):
            door.enter(REC, old.get, "192.0.2.1")
        assert door.enter(REC, now.get, "192.0.2.1").peer
        raw = wire.canon({"records": []})
        assert s.take(REC, raw, old) == 403 and s.take(REC, raw, now) == 200
    finally:
        s.close()


@ALL
def test_a_fetcher_takes_large_messages_as_soon_as_it_is_in_the_list(w, program, monkeypatch):
    """It starts without a position, on its real server: from an oracle it takes nothing before the change, and
    after it also a body that only oracles may send."""
    made = []
    if program is C:
        from fetchers.c import core
        real = core.Server
        monkeypatch.setattr(core, "Server", lambda *a, **kw: made.append(real(*a, **kw)) or made[-1])
    w.node.set(w.blocks[:FIRST - 2])
    s = w.launch(program, w.gone, new=True)
    s.start()

    def post(obj, h):
        if program is not C:
            return raw_post(s.port, REC, wire.canon(obj), h)[0]
        port = made[0].srv.sockets[0].getsockname()[1]
        return s.loop.run_until_complete(s.loop.run_in_executor(None, raw_post, port, REC, wire.canon(obj), h))[0]

    assert s.place() == (None, {}, None)
    small = {"records": []}
    assert post(small, signed_by(w, KEYS[1][1], 1, 0)) == 403
    assert post(BIG, signed_by(w, KEYS[1][1], 1, 0, obj=BIG)) in (413, None)
    after(w, s)
    assert s.place()[0] == 2
    assert post(BIG, signed_by(w, KEYS[1][1], 0, 2, obj=BIG, keys=w.keys)) == 200
    assert post(small, signed_by(w, KEYS[1][1], 1, 2, keys=w.keys)) == 403                    # its position in the old list
    if made:
        made[0].srv.close()


@ALL
def test_a_message_read_after_the_change_is_still_from_the_oracle_that_signed_it(w, program):
    """Taken under the old list, read under the new one."""
    s, got = w.launch(program, 1), []
    before(w, s)
    seen = lambda msg, frm: got.append(frm)
    s.f.on_records = s.f._on_records = seen
    old = s.f.seat
    if program is C:                             # it reads a message at once: here just before it sees the change
        after(w, s)
    raw = wire.canon({"records": []})
    for number in (2, 0):
        h = signed_by(w, KEYS[number][1], number, 1)
        if program is C:
            s.f.seat = old
            assert s.take(REC, raw, h) == 200
        else:
            assert raw_post(s.port, REC, raw, h)[0] == 200
    assert program is C or got == []
    after(w, s)
    assert got == [1]                            # 2 is at 1 now, and 0 is no oracle any more


# ------------------------------------------------------------------------------- what is sent

NEW = crypto.wallet_keys(b"\x07" * 32)
LATER = wire.Seat(tuple(PKS[:2]) + (NEW[0],), 0, {})         # only the keys and positions matter


@pytest.fixture
def sender():
    ends = []
    yield lambda which, url: _sender(which, url, ends)
    for end in ends:
        end()


def head(m):
    return {k.lower(): v for k, v in m[2].items()}


@pytest.mark.parametrize("which", ["a", "b", "c"])
def test_waiting_messages_when_the_list_changes(sender, which):
    """The peer had no place for them. Then the list changes: this fetcher goes from 0 to 1, the peer from 1 to 2.
    Passed-on records are signed again and arrive. The rest belongs to a turn that is over."""
    peer = _Peer(503, 5)
    try:
        send, f = sender(which, peer.url)
        kinds = ["/oracle/" + x for x in ("proposal", "answer", "signature", "snapshot", "records")]
        for path in kinds:
            send(path, {"records": [], "was": path})
        assert _wait(lambda: peer.tries == 5)
        keys = (NEW[0],) + tuple(PKS[:2])
        f.seat = wire.Seat(keys, 1, {0: "http://127.0.0.1:9", 2: peer.url})
        assert _wait(lambda: peer.took)
        time.sleep(1.2)
        assert [(p, o["was"]) for p, o, _ in peer.took] == [(REC, REC)] and peer.tries == 6
        h = head(peer.took[0])
        assert wire.open_message(PARAMS, keys, 2, REC, wire.canon(peer.took[0][1]), lambda n: h.get(n.lower()))[0] == 1
    finally:
        peer.srv.shutdown()


@pytest.mark.parametrize("which", ["a", "b", "c"])
def test_waiting_records_for_an_oracle_that_left(sender, which):
    peer = _Peer(503, 1)
    try:
        send, f = sender(which, peer.url)
        send(REC, {"records": []})
        assert _wait(lambda: peer.tries)
        f.seat = wire.Seat(tuple(PKS), None, {})         # this fetcher itself is not in the list
        time.sleep(1.5)
        assert peer.tries == 1
    finally:
        peer.srv.shutdown()


def test_a_keeps_one_queue_for_each_address(w):
    """So the oracle that is at a position now does not wait behind messages to the one before it."""
    from fetchers.a.fetcher import Outbox
    s = w.launch(A, 1)
    s.f.out, put = Outbox(1), []
    s.f.out.put = lambda key, m: put.append((key, m.url))
    before(w, s)
    s.f.send_all(REC, {"records": []})
    after(w, s)
    s.f.send_all(REC, {"records": []})
    assert sorted(put[:2] + put[-2:]) == sorted(2 * [("http://%d" % j, "http://%d%s" % (j, REC)) for j in (0, 2)])


def test_a_passes_a_record_on_to_everyone_but_the_one_it_came_from(w):
    class Rec:
        h = b"h"

        def wire(self):
            return {"type": "keep", "hex": "00"}

    s = w.launch(A, 1)
    before(w, s)
    s.f.pass_on(Rec(), PKS[2])                   # at position 2 then, at 1 when the record goes out
    after(w, s)
    s.f.flush_pass()
    assert {to for to, path, _, _ in s.out if path == REC} == {0}                # the number of the new oracle


# ------------------------------------------------------------------------------- the operator's line

@ALL
def test_a_lost_operator_line_stops_nothing(w, program, monkeypatch):
    """Standard error is on a full disk when the position changes."""
    class Full:
        def write(self, text):
            raise OSError("no space left")

        def flush(self):
            raise OSError("no space left")

    s = w.launch(program, 1)
    before(w, s)
    with monkeypatch.context() as mp:
        mp.setattr(sys, "stderr", Full())
        after(w, s)
    assert s.place()[0] == s.f.status()["position"] == 0
    with open(s.f.conf["data_dir"] + "/events.jsonl") as f:
        notes = [json.loads(x)["msg"] for x in f if '"note"' in x]
    assert "position 1 " in notes[0] and "position 0 " in notes[-1]
