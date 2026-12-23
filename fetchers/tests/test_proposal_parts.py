"""08 section 9, Propose and Check and sign: a proposal carries no records, and the ones an oracle lacks travel in
parts, so that every message stays under the limit of the wire however many sign-ups wait. Every fetcher plays the
proposer against every other as the signer; the messages are carried by hand, as the JSON they would be sent as."""
import asyncio
import importlib
import json
import types

import pytest

from goose3.chain import Wallet
from goose3.codec import _frame_snapshot, _Reader
from goose3.difficulty import HeaderChain
from goose3.records import sign_keep, sign_request
from goose3.state import SciState, State, User, ZERO32

from fetchers import wire
from fetchers.c.xmlread import code_of
from fetchers.tests.helpers import PARAMS, PKS, conf

E = 1800014400                                   # position 0 has turn 0 of this export
READY = E + 1200
TIP = 100
FULL = PARAMS.MAX_SNAP_CONFIRMS
assert E // 14400 % 3 == 0


class Rig:
    """One fetcher without network, threads or node: a synthetic chain, one file, and what it sends in `out`."""

    def __init__(self, pos, tmp, names, users=(), pkg="fetchers"):
        self.number = self.pos = pos
        self.tmp, self.names, self.pkg = tmp, names, pkg
        self.keys = tuple(PKS)
        self.users, self.height = list(users), TIP
        self.vt = READY + 10
        self.start()

    def mod(self, name):
        return importlib.import_module("%s.%s" % (self.pkg, name))

    def start(self):
        """A fresh process on the same data folder."""
        self.out = []
        self.f = self.make(conf(self.tmp, position=self.number,
                                peers={str(j): "u%d" % j for j in range(3) if j != self.number}))
        self.f.clock.now = lambda: self.vt
        self.chain_at(self.height)
        self.file()

    def headers(self, tip):
        self.height = tip
        g = PARAMS.genesis_state().sci
        S = State.from_accounts({}, sci=SciState((g.oracles[0], self.keys), users=self.users))
        return HeaderChain.synthetic(PARAMS, tip), {h: S for h in range(tip + 1)}

    def new_list(self, keys):
        """The next block brings a new oracle list."""
        self.pos = keys.index(PKS[self.number])
        self.keys = tuple(keys)
        self.f.chain.seats.block(self.height + 1, self.keys)
        self.chain_at(self.height + 1)

    def post(self, to, path, obj):
        self.out.append((to, path, json.dumps(obj).encode()))

    def sent(self, path, to=None):
        return [json.loads(b) for j, p, b in self.out if p == path and to in (None, j)]


class A(Rig):
    def make(self, c):
        f = self.mod("a.fetcher").Fetcher(c)
        f.peer_post, f.out.post = self.post, lambda *a, **k: None
        f.next_fetch = f._next_poll = float("inf")
        return f

    def chain_at(self, tip):
        ch = self.f.chain
        ch.hc, ch.states = self.headers(tip)
        ch.synced = True
        ch._pub()

    def file(self):
        users = {u: (n, 79, c) for u, (n, c) in self.names.items()}
        self.f.files[E] = self.mod("a.fetcher").FileData(E, bytes(32), users, READY, READY)
        self.f.newest_export = E

    def hold(self, kind, raw):
        r = self.mod("a.recs").parse(kind, raw)
        (self.f.store.req if kind == "request" else self.f.store.keep)[r.uid] = r
        self.f.store.dirty = True

    def held(self):
        return len(self.f.store.req) + len(self.f.store.keep)

    def tick(self):
        self.f.tick()

    def take(self, frm, path, body):
        """frm: the number of the fetcher that sent it."""
        self.f.put(path[len("/oracle/"):], json.loads(body), PKS[frm])
        self.f.tick()

    def intake(self):
        """What the worker thread does."""
        st = self.f.store
        while (job := st._next()) is not None:
            st._work(job)
        st.save()

    def copies(self):
        return self.f.copies


class B(Rig):
    def make(self, c):
        o = self.mod("b.oracle").Oracle(c)
        o.send_peer, o.sender = self.post, types.SimpleNamespace(post=lambda *a, **k: None)
        o.store.load()
        return o

    def chain_at(self, tip):
        ch = self.f.chain
        ch.headers, ch.states = self.headers(tip)
        ch.synced = True
        ch.version += 1

    def file(self):
        users = {u: (n, 79, c) for u, (n, c) in self.names.items()}
        self.f.files[E] = self.mod("b.oracle").FileInfo(E, bytes(32), READY - 1200, users, 1200, 0)
        self.f.newest = E

    def hold(self, kind, raw):
        r = self.mod("b.build").decode(kind, raw)
        (self.f.store.req if kind == "request" else self.f.store.keep)[r.obj.user_id] = r
        self.f.store.dirty = True

    def held(self):
        return len(self.f.store.req) + len(self.f.store.keep)

    def tick(self):
        self.f.tick()

    def take(self, frm, path, body):
        self.f.post_in(path[len("/oracle/"):], json.loads(body), PKS[frm])
        self.f.tick()

    def intake(self):
        st = self.f.store
        while (it := st._next()) is not None:
            st.process(it.kind, it.raw, it.sender)
        st.save(force=True)

    def copies(self):
        return self.f.copies


class C(Rig):
    def make(self, c):
        asyncio.set_event_loop(LOOP)
        f = self.mod("c.core").Fetcher(c)
        f.send_to, f.spawn = self.post, lambda coro: coro.close()
        self.loaded = False
        return f

    def chain_at(self, tip):
        ch = self.f.chain
        ch.hc, ch.states = self.headers(tip)
        ch.synced = True
        if self.loaded:
            self.f.on_tip()

    def file(self):
        Row = self.mod("c.xmlread").Row
        users = {u: Row(n, 79, c) for u, (n, c) in self.names.items()}
        self.f.files[E] = self.f.newest = self.mod("c.core").ExportFile(E, bytes(32), users, READY - 1200, READY, 0)
        self.f.store.load()
        self.loaded = True

    def hold(self, kind, raw):
        r = self.mod("c.recs").get_rec(kind, raw)
        self.f.store.held[kind][r.uid] = r

    def held(self):
        return sum(self.f.store.counts().values())

    def tick(self):
        self.f.tick()

    def take(self, frm, path, body):
        msg, name = json.loads(body), path[len("/oracle/"):]
        self.f._take(lambda j: getattr(self.f, "on_" + name)(msg, *([j] if name in ("proposal", "answer") else [])),
                     PKS[frm])

    def intake(self):
        st = self.f.store
        while (nxt := st._next()) is not None:
            _, sender, (rec, fut, source) = nxt
            st._process(rec, fut, sender, source)
        st.save()

    def copies(self):
        return self.f.scopies


LOOP = asyncio.new_event_loop()
KINDS = {"a": A, "b": B, "c": C}
PAIRS = [(p, s) for p in KINDS for s in KINDS if p != s]
TALK = ("/oracle/proposal", "/oracle/answer")


@pytest.fixture(params=PAIRS, ids=["%s-to-%s" % x for x in PAIRS])
def pair(request, tmp_path):
    """make(names, users) gives the proposer, at position 0, and the signer, at position 1."""
    def make(names, users=(), pkgs=("fetchers", "fetchers")):
        return [KINDS[k](i, tmp_path / str(i), names, users, pkgs[i]) for i, k in enumerate(request.param)]
    return make


@pytest.fixture(scope="module")
def full():
    """A full snapshot of sign-ups: (names, {user ID: request}), every request with an agreement (the largest)."""
    old = Wallet.from_int(1)
    names, reqs = {}, {}
    for i in range(FULL):
        w, u = Wallet.from_int(70000 + i), 5000 + i
        names[u] = ("n [%s]" % code_of(w.addr), 1000 + i)
        reqs[u] = sign_request(PARAMS, u, w.addr, 60, w.pk, w.sk, old=(old.pk, old.sk)).encode()
    return names, reqs


def some(full, n):
    names, reqs = full
    ids = sorted(reqs)[:n]
    return {u: names[u] for u in ids}, {u: reqs[u] for u in ids}


def carry(p, s, lose=lambda path, n: False, rounds=60):
    """Carries what the two send each other until both are silent. A body over the limit is dropped unread, as the
    real servers do. Returns the sizes of the bodies and the most records in one message."""
    sizes, most, n = [], 0, 0
    while True:
        todo = [(a, b, path, body) for a, b in ((p, s), (s, p)) for to, path, body in a.out
                if to == b.pos and path in TALK]
        for r in (p, s):
            r.log = getattr(r, "log", []) + r.out
            r.out = [m for m in r.out if m[1] not in TALK]
        if not todo:
            return sizes, most
        for a, b, path, body in todo:
            n += 1
            assert n <= rounds, "the two never stop"
            sizes.append(len(body))
            most = max(most, len(json.loads(body)["records"]))
            if len(body) <= wire.MAX_ORACLE_BODY and not lose(path, n):
                b.take(a.number, path, body)


def signed(s):
    """The cores the signer has sent its signature for."""
    return {m["core"] for m in s.sent("/oracle/signature")}


def confirms(core):
    return _frame_snapshot(_Reader(bytes.fromhex(core) + b"\x00")).confirms


def hold_all(r, reqs):
    for raw in reqs.values():
        r.hold("request", raw)


# ------------------------------------------------------------------------------- the size

def test_nothing_missing_no_record_travels(pair, full):
    names, reqs = full
    p, s = pair(names)
    hold_all(p, reqs)
    hold_all(s, reqs)
    p.tick()
    first = p.sent("/oracle/proposal", 1)
    assert len(first) == 1 and first[0]["records"] == [] and len(confirms(first[0]["core"])) == FULL
    sizes, _ = carry(p, s)
    assert len(sizes) == 1 and sizes[0] < 1024 * 1024
    assert signed(s) == {first[0]["core"]}


@pytest.mark.parametrize("holder", ["proposer", "signer"])
def test_a_full_snapshot_of_sign_ups_only_one_of_the_two_holds(pair, full, holder):
    names, reqs = full
    p, s = pair(names)
    hold_all(p if holder == "proposer" else s, reqs)
    p.tick()
    sizes, most = carry(p, s)
    assert max(sizes) < wire.MAX_ORACLE_BODY // 2 and most <= 2 * wire.PART_USERS
    assert [len(confirms(c)) for c in signed(s)] == [FULL]
    # one part after the other: a question and what it brings for every PART_USERS user IDs
    assert len(sizes) == 1 + 2 * (FULL // wire.PART_USERS)


def test_each_holds_half(pair, full):
    names, reqs = some(full, 600)
    p, s = pair(names)
    for u, raw in reqs.items():
        (p if u % 2 else s).hold("request", raw)
    p.tick()
    carry(p, s)
    assert [len(confirms(c)) for c in signed(s)] == [600]


# ------------------------------------------------------------------------------- one record, lost messages

def test_one_record_the_signer_lacks(pair, full):
    names, reqs = some(full, 3)
    p, s = pair(names)
    hold_all(p, reqs)
    hold_all(s, {u: raw for u, raw in reqs.items() if u != 5001})
    p.tick()
    carry(p, s)
    ans = [json.loads(b) for _, path, b in s.log if path == "/oracle/answer"]
    assert [(a["user_ids"], a["records"]) for a in ans] == [([5001], [])]
    back = [json.loads(b)["records"] for to, path, b in p.log if path == "/oracle/proposal" and to == 1]
    assert back == [[], [{"type": "request", "hex": reqs[5001].hex()}]]
    assert json.loads(p.log[-1][2])["user_ids"] == [5001]
    assert [len(confirms(c)) for c in signed(s)] == [3]


@pytest.mark.parametrize("lost", ["/oracle/answer", "/oracle/proposal"])
def test_a_lost_part_is_asked_for_again_when_the_tip_moves(pair, full, lost):
    names, reqs = some(full, 2 * wire.PART_USERS)
    p, s = pair(names)
    hold_all(p, reqs)
    p.tick()
    carry(p, s, lose=lambda path, n: path == lost and n > 1)
    assert signed(s) == set()
    s.chain_at(TIP + 1)
    s.tick()
    carry(p, s)
    assert [len(confirms(c)) for c in signed(s)] == [len(reqs)]


def test_a_slow_proposer_gets_one_question_at_a_time(pair, full):
    """The tip moves three times before the first part is back: the part is asked for again each time, and when all
    four copies of it arrive, only one question for the next part goes out."""
    names, reqs = some(full, 3 * wire.PART_USERS)
    p, s = pair(names)
    hold_all(p, reqs)
    p.tick()
    s.take(0, "/oracle/proposal", next(b for to, _, b in p.out if to == 1))
    for i in range(1, 4):
        s.chain_at(TIP + i)
        s.tick()
    asked = [b for _, path, b in s.out if path == "/oracle/answer"]
    assert len(asked) == 4 and set(asked) == {asked[0]}
    p.out, s.out = [], []
    for b in asked:
        p.take(1, "/oracle/answer", b)
    for b in [b for to, path, b in p.out if to == 1]:
        s.take(0, "/oracle/proposal", b)
    assert [m["user_ids"] for m in s.sent("/oracle/answer")] == [sorted(reqs)[wire.PART_USERS:2 * wire.PART_USERS]]


def test_a_proposer_that_never_answers_is_asked_a_few_times_and_the_copy_still_ends(pair, full):
    names, reqs = some(full, 3)
    p, s = pair(names)
    hold_all(p, reqs)
    p.tick()
    carry(p, s, lose=lambda path, n: path == "/oracle/answer")
    for i in range(1, 6):                        # it asks once for each new tip, not on every tick
        s.vt += 50
        s.chain_at(TIP + i)
        for _ in range(5):
            s.tick()
        assert len(s.sent("/oracle/answer")) == i
    assert 0 in s.copies()
    s.vt = READY + 10 + 300                      # 5 minutes after the first proposal
    s.tick()
    assert 0 not in s.copies()
    s.out = []
    s.chain_at(TIP + 7)
    s.tick()
    assert s.out == [] and signed(s) == set()


def test_a_signer_ahead_of_the_proposers_record_waits_for_its_tip(pair, full):
    """A record whose `made` this oracle's tip has not reached is asked for, and counts once the tip is there."""
    w = Wallet.from_int(81000)
    names = {7: ("n [%s]" % code_of(w.addr), 5)}
    p, s = pair(names)
    s.chain_at(TIP - 1)
    p.hold("request", sign_request(PARAMS, 7, w.addr, TIP, w.pk, w.sk).encode())
    p.tick()
    carry(p, s)
    assert signed(s) == set()
    s.chain_at(TIP)
    s.tick()
    carry(p, s)
    assert [len(confirms(c)) for c in signed(s)] == [1]


# ------------------------------------------------------------------------------- the owner's cancel

def test_a_cancel_that_comes_between_two_parts_stops_the_move(pair, full):
    names, reqs = some(full, 2 * wire.PART_USERS)
    owner, thief = Wallet.from_int(82001), Wallet.from_int(82002)
    move_at = 1                                  # the wait is over: a build completes the move
    victim = User(9000, owner.addr, 0, thief.addr, move_at, 5, 79, 0, 0)
    names[9000] = ("n [%s]" % code_of(thief.addr), 5)       # the highest user ID: it is named in the last part
    ask = sign_request(PARAMS, 9000, thief.addr, 60, thief.pk, thief.sk).encode()
    p, s = pair(names, [victim])
    hold_all(p, reqs)
    for r in (p, s):
        r.hold("request", ask)
    keep = sign_keep(PARAMS, 9000, owner.addr, 90, owner.pk, owner.sk).encode()
    p.tick()
    assert (9000, thief.addr, 0) in confirms(p.sent("/oracle/proposal", 1)[0]["core"])

    def cancel_after_the_first_answer(path, n):
        if n == 2:
            s.hold("keep", keep)
        return False

    carry(p, s, lose=cancel_after_the_first_answer)
    assert len(signed(s)) == 1
    c = confirms(signed(s).pop())
    assert (9000, owner.addr, 2) in c and (9000, thief.addr, 0) not in c and len(c) == len(reqs) + 1


def test_the_copy_lives_5_minutes_from_the_first_proposal_not_from_the_last_part(pair, full):
    names, reqs = some(full, 3 * wire.PART_USERS)
    p, s = pair(names)
    hold_all(p, reqs)
    p.tick()
    first = []

    def later(path, n):
        if path == "/oracle/proposal":
            first.append(s.copies().get(0))
            p.vt = s.vt = s.vt + 80              # a slow line: each part takes 80 seconds
        return False

    carry(p, s, lose=later)
    assert first[1] is not None and first[1] is first[2]
    s.vt = READY + 10 + 80 + 300
    s.tick()
    assert s.copies().get(0) is not first[1]


# ------------------------------------------------------------------------------- another oracle list

def test_parts_under_way_when_the_oracle_list_changes(pair, full):
    """The two get other positions after the first part. The turn is over, what was still on the way starts nothing,
    and the proposer's next turn, at its new position, brings all the sign-ups."""
    names, reqs = some(full, 3 * wire.PART_USERS)
    p, s = pair(names)
    hold_all(p, reqs)
    p.tick()
    carry(p, s, lose=lambda path, n: n > 4)
    late = {path: [b for to, x, b in r.log if x == path and to == 1 - r.pos][-1] for r, path in zip((p, s), TALK)}
    assert signed(s) == set() and s.copies()
    new = next(k for i in range(1000) for k in [Wallet.from_int(83000 + i).pk] if k < PKS[0])
    for r in (p, s):
        r.new_list([new] + PKS[:2])              # the third oracle is replaced, by one whose key comes first
        r.tick()
    assert (p.f.seat.pos, s.f.seat.pos) == (1, 2) and not s.copies()
    s.take(0, TALK[0], late[TALK[0]])
    p.take(1, TALK[1], late[TALK[1]])
    assert not [m for r in (p, s) for m in r.out if m[1] in TALK] and signed(s) == set()
    p.vt = s.vt = READY + 310                    # the turn of position 1, some blocks later
    p.chain_at(TIP + 5)
    p.tick()
    carry(p, s)
    s.chain_at(TIP + 5)                          # B looks at a new proposal when a block has come
    s.tick()
    carry(p, s)
    core, = signed(s)
    assert len(confirms(core)) == len(reqs)
    sig, = s.sent("/oracle/signature", p.pos)
    assert sig["position"] == 2
    p.take(1, "/oracle/signature", json.dumps(sig).encode())
    done = p.sent("/oracle/snapshot", s.pos)
    assert [_frame_snapshot(_Reader(bytes.fromhex(m["hex"]))).signers for m in done] == [1 << 1 | 1 << 2]


# ------------------------------------------------------------------------------- restarts

def test_a_restarted_signer_goes_on_from_what_it_holds(pair, full):
    names, reqs = some(full, 3 * wire.PART_USERS)
    p, s = pair(names)
    hold_all(p, reqs)
    p.tick()
    carry(p, s, lose=lambda path, n: n > 3)      # one part has arrived, the next question is lost
    s.intake()
    assert s.held() == wire.PART_USERS
    s.start()
    assert s.held() == wire.PART_USERS and s.copies() == {}
    late = [b for to, path, b in p.log if path == "/oracle/proposal" and to == 1][-1]
    s.take(0, "/oracle/proposal", late)          # sent again by the network, or the answer to a question before
    assert len(s.sent("/oracle/answer")) == 1
    carry(p, s)
    assert [len(confirms(c)) for c in signed(s)] == [len(reqs)]


def test_a_restarted_proposer_proposes_again_and_the_signer_goes_on(pair, full):
    names, reqs = some(full, 3 * wire.PART_USERS)
    p, s = pair(names)
    hold_all(p, reqs)
    if isinstance(p, C):
        p.f.store.dirty = True
    p.intake()
    p.tick()
    carry(p, s, lose=lambda path, n: n > 3)
    p.start()
    assert p.held() == len(reqs)
    p.tick()
    carry(p, s)
    s.chain_at(TIP + 1)                          # the question that was lost with the old process
    s.tick()
    carry(p, s)
    assert [len(confirms(c)) for c in signed(s)] == [len(reqs)]


# ------------------------------------------------------------------------------- other senders

def test_records_that_come_with_a_first_proposal_are_still_used(pair, full):
    """A fetcher from before this rule sends the record behind every confirm at once."""
    names, reqs = some(full, 5)
    p, s = pair(names)
    hold_all(p, reqs)
    p.tick()
    msg = p.sent("/oracle/proposal", 1)[0]
    msg["records"] = [{"type": "request", "hex": raw.hex()} for raw in reqs.values()]
    s.take(0, "/oracle/proposal", json.dumps(msg).encode())
    assert signed(s) == {msg["core"]} and s.sent("/oracle/answer") == []


def test_an_answer_that_names_everybody_brings_one_part(pair, full):
    names, reqs = some(full, 3 * wire.PART_USERS)
    p, _ = pair(names)
    hold_all(p, reqs)
    p.tick()
    core = p.sent("/oracle/proposal", 1)[0]["core"]
    p.out = []
    ask = {"export_time": E, "t": 0, "core": core, "user_ids": sorted(reqs, reverse=True), "records": []}
    p.take(1, "/oracle/answer", json.dumps(ask).encode())
    back = p.sent("/oracle/proposal")
    assert len(back) == 1 and {r["hex"] for r in back[0]["records"]} == {
        reqs[u].hex() for u in sorted(reqs)[:wire.PART_USERS]}
