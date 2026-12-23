"""08 §10.3: intake, setting aside, holding, deleting, queues, disk."""
import threading

from goose3 import records
from goose3.chain import Wallet
from goose3.state import SciState, State

from fetchers.b import files
from fetchers.b.store import Store, sender_of
from fetchers.b.tests.test_build import mkuser, params, state

P = params()
W = [Wallet.from_int(9000 + i) for i in range(6)]


class FakeChain:
    synced = True

    def __init__(self, tip, S):
        self.tip, self.S = tip, S

    def tip_state(self):
        return self.S


class Fake:
    def __init__(self, tmp, tip=1000, users=None, S=None):
        self.params = P
        self.knobs = {"per_sender_queue": 4, "made_ahead": 6, "request_life_blocks": 20160}
        self.lk = threading.RLock()
        self.chain = FakeChain(tip, S if S is not None else state(P))
        self.users = users
        self.passed = []
        self.events = []
        self.store = Store(self, str(tmp / "records.json"))

    def newest_users(self):
        return self.users

    def log(self, ev, **kw):
        self.events.append((ev, kw))

    def passon(self, rec):
        self.passed.append(rec.raw)


def request(uid, w, made, old=None):
    return records.sign_request(P, uid, w.addr, made, w.pk, w.sk,
                                None if old is None else (old.pk, old.sk)).encode()


def good_file(*pairs):
    return {uid: ("[%s]" % files.code(w.addr), 79, 1) for uid, w in pairs}


def test_take_known_replace_and_tiebreaks(tmp_path):
    o = Fake(tmp_path, users=good_file((7, W[0]), (8, W[1])))
    s = o.store
    a = request(7, W[0], 990)
    assert s.process("request", a, "1.1.1.1")[0] == "taken"
    assert s.process("request", a, "1.1.1.1")[0] == "known"
    assert s.process("request", request(7, W[0], 980), "x")[0] == "refused"          # lower made
    newer = request(7, W[0], 995)
    assert s.process("request", newer, "x")[0] == "taken"
    assert s.req[7].raw == newer
    # equal made: agreed 1 before 0
    ag = request(8, W[1], 990, old=W[2])
    plain = request(8, W[1], 990)
    assert s.process("request", plain, "x")[0] == "taken"
    assert s.process("request", ag, "x")[0] == "taken"
    assert s.req[8].raw == ag
    assert s.process("request", plain, "x")[0] == "refused"
    assert len(o.passed) == 4 and len(set(o.passed)) == 4                             # each passed on once


def test_refusals(tmp_path):
    o = Fake(tmp_path, users=good_file((7, W[0])))
    s = o.store
    assert s.process("request", b"junk", "x")[1].startswith("layout")
    assert "6 blocks" in s.process("request", request(7, W[0], 1007), "x")[1]
    assert "code not seen" in s.process("request", request(9, W[3], 990), "x")[1]    # user not in file
    o.users = {7: ("no code", 0, 1)}
    assert "code not seen" in s.process("request", request(7, W[0], 990), "x")[1]
    o.users = good_file((7, W[0]))
    bad = bytearray(request(7, W[0], 990))
    bad[100] ^= 1
    assert s.process("request", bytes(bad), "x")[0] == "refused"
    # agreed with a bad old signature
    r = records.sign_request(P, 7, W[0].addr, 990, W[0].pk, W[0].sk, (W[1].pk, W[1].sk))
    r.old_sig = bytes(2420)
    assert "agreement" in s.process("request", r.encode(), "x")[1]
    assert s.req == {}


def test_set_aside_and_recheck(tmp_path):
    o = Fake(tmp_path, users=good_file((7, W[0])))
    s = o.store
    r = request(7, W[0], 1003)
    assert s.process("request", r, "x")[0] == "set_aside"
    assert s.req == {} and s.aside_req[7].raw == r and s.held_set().count() == 0       # not held
    assert s.process("request", request(7, W[0], 1002), "x")[0] == "refused"          # one per user: the highest made
    assert s.process("request", request(7, W[0], 1005), "x")[0] == "set_aside"
    assert s.aside_req[7].obj.made == 1005
    o.chain.tip = 1005
    s.sweep()
    assert s.aside_req == {}
    item = s.q["request"]["oracle:aside"].pop()
    assert s.process("request", item.raw, "oracle:aside", recheck=True)[0] == "taken"
    assert s.req[7].obj.made == 1005


def test_deletions(tmp_path):
    o = Fake(tmp_path, users=good_file((7, W[0])))
    s = o.store
    s.process("request", request(7, W[0], 990), "x")
    s.sweep()
    assert 7 in s.req
    o.users = {7: ("[%s] and [%s]" % (files.code(W[0].addr), files.code(W[0].addr)), 0, 1)}   # two codes
    s.sweep()
    assert 7 not in s.req
    o.users = good_file((7, W[0]))
    s.process("request", request(7, W[0], 990), "x")
    o.chain.tip = 990 + 20160 + P.SNAP_AGE_BLOCKS                                                 # not below the tip yet
    s.sweep()
    assert 7 in s.req
    o.chain.tip = 990 + 20160 + P.SNAP_AGE_BLOCKS + 1
    s.sweep()
    assert 7 not in s.req


def test_keep_rules_and_deletion(tmp_path):
    U = mkuser(7, W[0].addr, move_to=W[1].addr, move_at=900)
    o = Fake(tmp_path, S=state(P, [U]))
    s = o.store
    k = records.sign_keep(P, 7, W[0].addr, 995, W[0].pk, W[0].sk).encode()
    assert s.process("keep", k, "x")[0] == "taken"
    k2 = records.sign_keep(P, 7, W[0].addr, 996, W[0].pk, W[0].sk).encode()
    assert s.process("keep", k2, "x")[0] == "taken" and s.keep[7].raw == k2
    other = records.sign_keep(P, 7, W[2].addr, 997, W[2].pk, W[2].sk).encode()
    assert s.process("keep", other, "x")[0] == "refused"                               # does not pay that address
    o.chain.S = state(P, [mkuser(7, W[0].addr)])                                       # no waiting move
    assert s.process("keep", records.sign_keep(P, 7, W[0].addr, 998, W[0].pk, W[0].sk).encode(), "x")[0] == "refused"
    s.sweep()
    assert 7 in s.keep                                                                 # still pays its addr
    o.chain.S = state(P, [mkuser(7, W[2].addr)])
    s.sweep()
    assert s.keep == {}


def test_queues_per_sender_newest_first_keeps_first(tmp_path):
    o = Fake(tmp_path)
    s = o.store
    for i in range(6):
        s.submit("request", b"r%d" % i, "1.1.1.1", wait=0)
    assert len(s.q["request"]["1.1.1.1"]) == 4                                         # a few per sender
    s.submit("request", b"x0", "2.2.2.2", wait=0)
    s.submit("request", b"x1", "2.2.2.2", wait=0)
    s.submit("keep", b"k0", "3.3.3.3", wait=0)
    order = []
    while True:
        it = s._next()
        if it is None:
            break
        order.append((it.kind, it.raw))
    assert order[0] == ("keep", b"k0")                                                  # keep records first
    assert order[1:] == [("request", b"r5"), ("request", b"x1"), ("request", b"r4"), ("request", b"x0"),
                         ("request", b"r3"), ("request", b"r2")]                        # turns; newest first


def test_sender_is_ipv4_or_ipv6_slash_48():
    assert sender_of("10.1.2.3") == "10.1.2.3"
    assert sender_of("2001:db8:1:2::5") == sender_of("2001:db8:1:ffff::9") == "2001:db8:1::/48"
    assert sender_of("2001:db8:2::5") != sender_of("2001:db8:1::5")


def test_disk_roundtrip(tmp_path):
    o = Fake(tmp_path, users=good_file((7, W[0])))
    s = o.store
    s.process("request", request(7, W[0], 990), "x")
    s.process("request", request(7, W[0], 1003), "x")
    s.save(force=True)
    o2 = Fake(tmp_path, users=good_file((7, W[0])))
    o2.store.load()
    assert o2.store.req[7].obj.made == 990 and o2.store.aside_req[7].obj.made == 1003
