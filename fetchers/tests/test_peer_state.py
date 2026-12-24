"""What a peer message may change: a proposal is kept only once its proposer's signature checks and only
when the proposer sent it, an answer counts only for a core the proposer sent, and a finished snapshot
is kept only when its signatures check."""
import asyncio
import collections
import threading
import types

import pytest

from goose3 import crypto
from goose3.codec import Snapshot

from fetchers import wire
from fetchers.tests.helpers import KEYS, PARAMS, PKS, conf

E = 1800014400
T = 2                                          # (E // 14400 + 2) % 3 is the proposer's position


def owner(t=T):
    return (E // 14400 + t) % 3


def core(base=120, file_hash=b"\x11" * 32):
    return Snapshot(E, base, file_hash=file_hash).core


def proposal(c, sk, t=T):
    sig = crypto.sign(sk, PARAMS.CHAIN_ID + c, PARAMS.CTX_SNAP)
    return {"export_time": E, "t": t, "core": c.hex(), "sig": sig.hex(), "b_hash": "00" * 32, "records": []}


def me_not_owner():
    return next(p for p in range(3) if p != owner())


def snapshot_raw(c, signers):
    sigs = [crypto.sign(KEYS[p][1], PARAMS.CHAIN_ID + c, PARAMS.CTX_SNAP) for p in signers]
    return c + bytes([sum(1 << p for p in signers)]) + b"".join(sigs)


# ------------------------------------------------------------------------------- A, B and C

READY = dict(export_time=E, file_hash=b"\x11" * 32, ready_at=0, ready_time=0)       # the file of export E


class SignerA:
    def __init__(self, tmp):
        from fetchers.a.fetcher import Fetcher
        self.f = Fetcher(conf(tmp, position=0))

    def file_ready(self):
        self.f.files[E] = types.SimpleNamespace(**READY)

    def take(self, msg, frm):
        self.f.on_proposal(msg, frm)

    def copy(self, pos):
        return self.f.copies.get(pos)

    def waiting(self):
        return {p.core.hex() for p in self.f.pending.values()}


class SignerB:
    def __init__(self, tmp):
        from fetchers.b.oracle import Oracle
        self.f = Oracle(conf(tmp, position=0))

    def file_ready(self):
        self.f.files[E] = types.SimpleNamespace(**READY)
        self.f.newest = E

    def take(self, msg, frm):
        self.f.post_in("proposal", msg, PKS[frm])
        self.f._drain()
        self.f._work_all(self.f.clock.now())

    def copy(self, pos):
        return self.f.copies.get(pos)

    def waiting(self):
        props = [p for c in self.f.copies.values() for p in c.props.values() if not p.done]
        return {p.core.hex() for p in props + list(self.f.pending.values())}


class SignerC:
    def __init__(self, tmp):
        from fetchers.c.core import Fetcher
        self.f = Fetcher(conf(tmp, position=0))

    def file_ready(self):
        self.f.files[E] = self.f.newest = types.SimpleNamespace(**READY)

    def take(self, msg, frm):
        self.f.on_proposal(msg, frm)

    def copy(self, pos):
        return self.f.scopies.get(pos)

    def waiting(self):
        return {p.core.hex() for p in self.f.pending if not p.done and not (p.copy is not None and p.copy.dead)}


@pytest.mark.parametrize("signer", [SignerA, SignerB, SignerC])
def test_an_old_proposal_sent_by_another_oracle_changes_nothing(tmp_path, signer):
    s = signer(tmp_path)
    s.file_ready()
    sk = KEYS[1][1]
    old, new = proposal(core(base=120), sk, t=1), proposal(core(base=240), sk, t=4)    # two turns of oracle 1
    s.take(new, 1)
    copy = s.copy(1)
    assert copy is not None and s.waiting() == {new["core"]}        # waits for the block its base names
    s.take(old, 2)
    assert s.copy(1) is copy and s.copy(2) is None and s.waiting() == {new["core"]}
    s.take(old, 1)                                                  # from its owner it counts
    assert s.copy(1) is not copy and old["core"] in s.waiting()


@pytest.mark.parametrize("signer", [SignerA, SignerB, SignerC])
@pytest.mark.parametrize("ready", [False, True])                    # does this oracle have the file of the export
def test_proposals_sent_by_another_oracle_never_push_out_a_waiting_one(tmp_path, signer, ready):
    s = signer(tmp_path)
    if ready:
        s.file_ready()
    new = proposal(core(base=240), KEYS[1][1], t=4)
    s.take(new, 1)
    for i in range(210):                                            # more than any of the three keeps
        c = core(file_hash=i.to_bytes(32, "big"))
        s.take(proposal(c, KEYS[1][1], t=1), 2)                     # names oracle 1's turn
        s.take(proposal(c, KEYS[2][1], t=2), 2)                     # names its own turn, signed
        s.take(dict(proposal(c, KEYS[2][1], t=2), sig="00" * 2420), 2)
    assert new["core"] in s.waiting()
    assert len(s.waiting()) <= 17                                   # the sender stays within its own places


def test_c_drops_a_proposal_before_it_waits(tmp_path):
    s = SignerC(tmp_path)
    s.f.ev = lambda name, **kw: seen.append((name, kw["proposer"], kw["result"], kw["item"]))
    c = core()
    for msg, frm, pos in [(proposal(c, KEYS[1][1], t=1), 2, 1),     # sent by another oracle
                          (proposal(c, KEYS[2][1], t=1), 1, 1),     # signed with another key
                          (proposal(c, KEYS[1][1], t=-2), 1, -1)]:  # no such turn
        seen = []
        s.take(msg, frm)
        assert seen == [("check", pos, "drop", 1)] and s.f.pending == []


def test_c_keeps_the_newest_16_proposals_of_one_proposer(tmp_path):
    s = SignerC(tmp_path)
    msgs = [proposal(core(file_hash=i.to_bytes(32, "big")), KEYS[1][1], t=1) for i in range(17)]
    for m in msgs:
        s.take(m, 1)
    assert s.waiting() == {m["core"] for m in msgs[1:]}


# ------------------------------------------------------------------------------- B

def test_b_junk_proposals_never_push_out_a_signed_one(tmp_path):
    from fetchers.b.oracle import Oracle
    o = Oracle(conf(tmp_path, position=me_not_owner()))
    real = proposal(core(), KEYS[owner()][1])
    o._on_proposal(real, owner())
    for i in range(1000):                       # unsigned, and signed by the wrong key
        junk = proposal(core(file_hash=i.to_bytes(32, "big")), KEYS[me_not_owner()][1])
        junk["sig"] = "00" * 2420 if i % 2 else junk["sig"]
        o._on_proposal(junk, owner())
    assert [p.core.hex() for p in o.pending.values()] == [real["core"]]
    # many signed proposals of one proposer stay within that proposer's places
    for i in range(100):
        o._on_proposal(proposal(core(base=240 + 120 * i), KEYS[owner()][1]), owner())
    assert len(o.pending) <= o.PENDING_PER_PROPOSER


def test_b_answer_counts_only_for_a_proposed_core(tmp_path):
    from fetchers.b.oracle import Oracle
    o = Oracle(conf(tmp_path, position=0))
    called = []
    o._propose = lambda pt, F, answer_from=None, **kw: called.append(answer_from)
    o.files[E] = object()
    c = core()
    o.pt = {"E": E, "t": T, "rs": types.SimpleNamespace(add=lambda r: None), "proposed": {c}}
    ans = {"export_time": E, "t": T, "core": core(base=240).hex(), "user_ids": [5], "records": []}
    o._on_answer(ans, 1)
    assert called == []
    o._on_answer(dict(ans, core=c.hex()), 1)
    assert called == [1]


# ------------------------------------------------------------------------------- C

def test_c_answer_counts_only_for_a_proposed_core():
    from fetchers.c.core import Fetcher, ProposerTurn
    f = object.__new__(Fetcher)
    f.seat = wire.Seat(PKS, 0, {1: "", 2: ""})
    called = []
    f.proposer_work = lambda back_to=None, **kw: called.append(back_to)
    f.store = types.SimpleNamespace(submit=lambda *a, **k: None)
    c = core()
    f.pturn = ProposerTurn(E, T, types.SimpleNamespace(extra={}))
    f.pturn.proposed.add(c)
    ans = {"export_time": E, "t": T, "core": core(base=240).hex(), "user_ids": [5], "records": []}
    f.on_answer(ans, 1)
    assert called == []
    f.on_answer(dict(ans, core=c.hex()), 1)
    assert called == [1]


# ------------------------------------------------------------------------------- A

def test_a_keeps_only_a_snapshot_whose_signatures_check(tmp_path):
    from fetchers.a.fetcher import Fetcher
    f = Fetcher(conf(tmp_path, position=0))
    c = core()
    good = snapshot_raw(c, [1, 2])
    bad = bytearray(good)
    bad[-5] ^= 1                                # one signature broken
    f.on_snapshot({"hex": bytes(bad).hex()}, 1)
    f.on_snapshot({"hex": (c + bytes([0b110]) + bytes(2 * 2420)).hex()}, 1)
    f.on_snapshot({"hex": snapshot_raw(c, [1]).hex()}, 1)         # fewer than k signers
    assert f.finished == [] and c not in f.finished_cores
    # the real one still goes through, also as A's own assembly
    f.add_sig(c, KEYS[1][0], crypto.sign(KEYS[1][1], PARAMS.CHAIN_ID + c, PARAMS.CTX_SNAP))
    f.add_sig(c, KEYS[2][0], crypto.sign(KEYS[2][1], PARAMS.CHAIN_ID + c, PARAMS.CTX_SNAP))
    assert [x["assembled"] for x in f.finished] == [True]
    f.on_snapshot({"hex": good.hex()}, 1)       # the same core again changes nothing
    assert len(f.finished) == 1


def test_a_finished_list_has_a_cap(tmp_path):
    from fetchers.a.fetcher import Fetcher
    f = Fetcher(conf(tmp_path, position=0))
    for i in range(wire.KEPT_FINISHED + 20):
        f.on_snapshot({"hex": snapshot_raw(core(file_hash=i.to_bytes(32, "big")), [1, 2]).hex()}, 1)
    assert len(f.finished) == wire.KEPT_FINISHED == len(f.finished_cores)


def test_c_hands_a_snapshot_to_the_node(monkeypatch):
    from fetchers.c import core as CC
    sent = []

    async def http(method, url, body=None, headers=None, timeout=10.0, limit=None):
        sent.append((url, headers))
        return 200, {}, b"{}"

    monkeypatch.setattr(CC, "http", http)
    f = object.__new__(CC.Fetcher)
    f.seat, f.conf = wire.Seat(PKS, 1, {}), {"node": "http://node"}
    f.chain = types.SimpleNamespace(tip=5)
    f.ev = lambda *a, **k: None
    c = core()
    fin = types.SimpleNamespace(snap=types.SimpleNamespace(encode=lambda: c), E=E, core=c, handed=None)

    async def go():
        f.tasks = set()
        f.hand_in(fin)
        await asyncio.gather(*f.tasks)

    asyncio.run(go())
    assert sent == [("http://node/snapshot", {"X-Goose-From": "1"})]


# ------------------------------------------------------------------------------- what stays in memory

def test_a_senders_user_ids_are_counted_up_to_a_fixed_size(monkeypatch):
    monkeypatch.setattr(wire, "KEPT_UIDS", 3)
    monkeypatch.setattr(wire, "KEPT_SENDERS", 2)
    seen = collections.defaultdict(set)
    for sender in "abc":
        for uid in (1, 1, 2, 3, 4):
            wire.note_uid(seen, sender, uid)
    assert seen == {"a": {1, 2, 3}, "b": {1, 2, 3}}


@pytest.mark.parametrize("which", ["a", "b", "c"])
def test_the_stores_count_that_way(monkeypatch, which):
    """Every store hands a record's user ID to the capped count, once its layout is right."""
    from goose3.chain import Wallet
    from goose3.records import sign_keep
    monkeypatch.setattr(wire, "KEPT_UIDS", 3)
    owner = Wallet.from_int(5001)
    ctx = types.SimpleNamespace(
        params=PARAMS, conf={"data_dir": "/nowhere"}, knobs={"per_sender_queue": 4, "made_ahead": 12},
        lk=threading.RLock(), chain=types.SimpleNamespace(tip=0, tip_state=lambda: None), newest_users=lambda: None,
        pub=lambda: types.SimpleNamespace(tip=0), event=lambda *a, **kw: None, ev=lambda *a, **kw: None)
    # good records, made too far above the tip
    raws = [sign_keep(PARAMS, uid, owner.addr, 40, owner.pk, owner.sk).encode() for uid in range(1, 6)]
    if which == "a":
        from fetchers.a.store import Store
        st = Store(ctx)
        for raw in raws:
            st.submit("keep", raw, "192.0.2.1")
        seen = st.sender_uids
    elif which == "b":
        from fetchers.b.store import Store
        st = Store(ctx, "/nowhere/records.json")
        for raw in raws:
            st.process("keep", raw, "192.0.2.1")
        seen = st.senders[1]
    else:
        from fetchers.c.store import Store
        st = Store(ctx)

        async def go():
            for raw in raws:
                await st.submit("keep", raw, "192.0.2.1")
        asyncio.run(go())
        seen = st.sender_uids
    assert seen == {"192.0.2.1": {1, 2, 3}}


def sig_of(c, j):
    return crypto.sign(KEYS[j][1], PARAMS.CHAIN_ID + c, PARAMS.CTX_SNAP)


def made(tmp_path, which):
    """(fetcher, its take-a-signature, its finished snapshots as cores)."""
    if which == "a":
        from fetchers.a.fetcher import Fetcher
        f = Fetcher(conf(tmp_path, position=0))
        return f, lambda body, frm: f.on_signature(body, frm), lambda: [x["core"] for x in f.finished]
    if which == "b":
        from fetchers.b.oracle import Oracle
        f = Oracle(conf(tmp_path, position=0))
        return f, lambda body, frm: f._on_signature(body), lambda: list(f.finished)
    from fetchers.c.core import Fetcher
    f = Fetcher(conf(tmp_path, position=0))
    f.spawn = lambda coro: coro.close()
    return f, lambda body, frm: f.on_signature(body), lambda: list(f.fin)


@pytest.mark.parametrize("which", ["a", "b", "c"])
def test_one_oracles_signatures_have_their_own_places(tmp_path, monkeypatch, which):
    """However many cores one oracle signs, only its newest stay, and the core another one signed still finishes."""
    monkeypatch.setattr(wire, "KEPT_SIGS", 5)
    f, take, finished = made(tmp_path, which)
    real = core()
    take({"core": real.hex(), "position": 1, "sig": sig_of(real, 1).hex()}, 1)
    for i in range(80):                                          # over the 64 that B kept in all
        c = core(file_hash=i.to_bytes(32, "big"))
        take({"core": c.hex(), "position": 2, "sig": sig_of(c, 2).hex()}, 2)
    assert len(f.sigs) == 6 and real in f.sigs and c in f.sigs
    take({"core": real.hex(), "position": 2, "sig": sig_of(real, 2).hex()}, 2)
    assert finished() == [real]


def test_c_keeps_no_signature_of_something_that_is_no_core(tmp_path):
    f, take, _ = made(tmp_path, "c")
    with pytest.raises(ValueError):                              # the message is refused
        take({"core": "ab" * 40, "position": 1, "sig": sig_of(b"\xab" * 40, 1).hex()}, 1)
    assert f.sigs == {}


@pytest.mark.parametrize("which", ["b", "c"])
def test_finished_snapshots_have_a_cap(tmp_path, monkeypatch, which):
    monkeypatch.setattr(wire, "KEPT_FINISHED", 3)
    f, take, finished = made(tmp_path, which)
    cores = [core(file_hash=i.to_bytes(32, "big")) for i in range(5)]
    for c in cores:
        for j in (1, 2):
            take({"core": c.hex(), "position": j, "sig": sig_of(c, j).hex()}, j)
    assert finished() == cores[2:]


def test_b_takes_no_snapshot_of_an_export_the_chain_has_passed(tmp_path):
    f, _, finished = made(tmp_path, "b")
    body = {"hex": snapshot_raw(core(), [1, 2]).hex()}
    sci = f.chain.tip_state().sci
    before, sci.last_export = sci.last_export, E
    f._on_snapshot(body)
    assert finished() == []
    sci.last_export = before
    f._on_snapshot(body)
    assert finished() == [core()]


def test_b_a_copy_keeps_the_newest_proposals_only(tmp_path):
    s = SignerB(tmp_path)
    s.file_ready()
    msgs = [proposal(core(base=240 + 120 * i), KEYS[1][1], t=1) for i in range(s.f.PENDING_PER_PROPOSER + 5)]
    for m in msgs:
        s.take(m, 1)
    assert s.waiting() == {m["core"] for m in msgs[5:]} == {p.core.hex() for p in s.copy(1).props.values()}
