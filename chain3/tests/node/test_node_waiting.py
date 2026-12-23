"""Brief W (the waiting list, 07 §4) and B-5."""
import pytest

from goose3 import chain as gchain, crypto

import nodehelp
from nodehelp import NOW, open_core, rich_params, sends
from goosenode import Limits, lib
from helpers import fast, short


@pytest.fixture(scope="module")
def base():
    return fast()


@pytest.fixture()
def counts(monkeypatch):
    """Counts of the signature checks."""
    c = {"mldsa": 0}
    real = crypto.verify
    monkeypatch.setattr(crypto, "verify", lambda *a, **k: (c.__setitem__("mldsa", c["mldsa"] + 1), real(*a, **k))[1])
    return c


def offer(core, peer, tx, now=NOW):
    return core.offer_tx(peer, tx.encode(), now)


# ------------------------------------------------------------------------------------------------ W-1

def test_W1_an_entry_is_judged_against_the_state_plus_the_same_senders_waiting_entries(tmp_path, base):
    p, ws = rich_params(base, 3, balance=3_100_000)          # with the 0.01 GOOSE fee
    core = open_core(tmp_path, p)
    w = ws[0]
    assert offer(core, "a", w.send(p, BURN_, 30_000, p.MIN_FEE, nonce=0)).status == "accepted"
    assert offer(core, "a", w.send(p, BURN_, 30_000, p.MIN_FEE, nonce=1)).status == "accepted"
    r = offer(core, "a", w.send(p, BURN_, 60_000, p.MIN_FEE, nonce=2))                 # the balance covers two sends, not a third this large
    assert r.status == "rejected" and r.code == "E_TX_FUNDS" and r.penalty == 0
    r = offer(core, "a", w.send(p, BURN_, 10, p.MIN_FEE, nonce=3))                      # a gap in the nonces
    assert r.status == "rejected" and r.code == "E_TX_NONCE"
    r = offer(core, "a", w.send(p, BURN_, 10, p.MIN_FEE, nonce=2))
    assert r.status == "accepted"
    assert len(core.waiting_txs()) == 3
    # another sender does not see them
    assert offer(core, "a", ws[1].send(p, BURN_, 80_000, p.MIN_FEE, nonce=0)).status == "accepted"
    core.close()


BURN_ = bytes(32)


def test_W1_a_stateless_failure_costs_points_and_bytes_that_are_no_entry_are_malformed(tmp_path, base):
    p, ws = rich_params(base, 2)
    core = open_core(tmp_path, p)
    r = offer(core, "a", ws[0].send(p, BURN_, 5, 1, nonce=0))                           # below MIN_FEE
    assert r.status == "rejected" and r.code == "E_TX_FEE" and r.penalty > 0
    tx = ws[0].send(p, BURN_, 5, p.MIN_FEE, nonce=0)
    bad = bytearray(tx.encode())
    bad[-1] ^= 1
    r = core.offer_tx("a", bytes(bad), NOW)
    assert r.status == "rejected" and r.code == "E_TX_SIG" and r.penalty > 0
    assert core.offer_tx("a", b"\x01" + b"\x00" * 40, NOW).status == "malformed"
    assert core.offer_tx("a", "text", NOW).status == "malformed"
    core.close()


# ------------------------------------------------------------------------------------------------ W-2

def test_W2_at_most_16_per_sender(tmp_path, base):
    p, ws = rich_params(base, 2)
    core = open_core(tmp_path, p)
    for tx in sends(p, ws[0], 16):
        assert offer(core, "a", tx).status == "accepted"
    r = offer(core, "a", ws[0].send(p, BURN_, 1000, p.MIN_FEE, nonce=16))
    assert r.status == "limited" and r.code == "SENDER_FULL"
    core.close()


def test_W2_when_full_the_lowest_fee_goes_first_with_the_same_senders_later_entries(tmp_path, base):
    p, ws = rich_params(base, 6)
    core = open_core(tmp_path, p, limits=Limits(WAIT_TXS=6))
    f = p.MIN_FEE
    a, b, c = ws[0], ws[1], ws[2]
    ta = sends(p, a, 3, fee=lambda i: f + 5 * (3 - i) + 10)         # a: nonce 0 fee f+25, 1: f+20, 2: f+15
    tb = sends(p, b, 3, fee=lambda i: f + 100 + i)                 # b: higher fees
    for t in ta + tb:
        assert offer(core, "x", t).status == "accepted"
    assert len(core.waiting_txs()) == 6
    # a newcomer with a fee not above the lowest (f+15) is refused, nothing changes
    low = c.send(p, BURN_, 1000, f + 15, nonce=0)
    assert offer(core, "x", low).status == "too_cheap" and len(core.waiting_txs()) == 6
    # one with a higher fee takes the place of the lowest, and a's entries after it go too: here the lowest is a's last
    new = c.send(p, BURN_, 1000, f + 16, nonce=0)
    r = offer(core, "x", new)
    assert r.status == "accepted" and len(core.waiting_txs()) == 6
    assert ta[2].encode() not in core.waiting_txs() and ta[1].encode() in core.waiting_txs()
    # make a's first entry the lowest: the later ones go with it, three in all
    core2 = open_core(tmp_path, p, name="b", limits=Limits(WAIT_TXS=6))
    ta2 = sends(p, a, 3, fee=lambda i: f + 10 + 20 * i)           # nonce 0 is the cheapest
    for t in ta2 + tb:
        offer(core2, "x", t)
    assert offer(core2, "x", c.send(p, BURN_, 1000, f + 11, nonce=0)).status == "accepted"
    left = core2.waiting_txs()
    assert all(t.encode() not in left for t in ta2) and c.send(p, BURN_, 1000, f + 11, nonce=0).encode() in left
    assert len(left) == 4
    core.close(), core2.close()


def test_W2_the_newcomer_that_depends_on_the_one_that_would_leave_does_not_get_in(tmp_path, base):
    p, ws = rich_params(base, 3)
    core = open_core(tmp_path, p, limits=Limits(WAIT_TXS=2))
    f = p.MIN_FEE
    t0 = ws[0].send(p, BURN_, 1000, f, nonce=0)
    t1 = ws[1].send(p, BURN_, 1000, f + 50, nonce=0)
    offer(core, "x", t0), offer(core, "x", t1)
    t0b = ws[0].send(p, BURN_, 1000, f + 90, nonce=1)             # needs t0, which is the lowest and would leave
    assert offer(core, "x", t0b).status == "too_cheap"
    assert len(core.waiting_txs()) == 2
    core.close()


def test_W2_total_bytes_are_bounded(tmp_path, base):
    p, ws = rich_params(base, 4)
    size = len(ws[0].send(p, BURN_, 5, p.MIN_FEE, nonce=0).encode())
    core = open_core(tmp_path, p, limits=Limits(WAIT_BYTES=size * 3 + 100))
    for i in range(3):
        assert offer(core, "x", ws[i].send(p, BURN_, 5, p.MIN_FEE + i, nonce=0)).status == "accepted"
    n = len(core.waiting_txs())
    assert core.waiting.bytes <= size * 3 + 100 and n == 3
    assert offer(core, "x", ws[3].send(p, BURN_, 5, p.MIN_FEE + 9, nonce=0)).status == "accepted"   # full: the lowest fee goes
    assert len(core.waiting_txs()) == 3 and core.waiting.bytes <= size * 3 + 100
    core.close()


def test_W2_entries_are_dropped_after_24_hours_with_the_same_senders_later_ones(tmp_path, base):
    p, ws = rich_params(base, 2)
    core = open_core(tmp_path, p)
    t = sends(p, ws[0], 3)
    offer(core, "x", t[0], NOW), offer(core, "x", t[1], NOW + 100), offer(core, "x", t[2], NOW + 200)
    offer(core, "x", ws[1].send(p, BURN_, 5, p.MIN_FEE, nonce=0), NOW + 50)
    core.tick(NOW + 24 * 3600 - 1)
    assert len(core.waiting_txs()) == 4
    core.tick(NOW + 24 * 3600)
    assert core.waiting_txs() == [ws[1].send(p, BURN_, 5, p.MIN_FEE, nonce=0).encode()] or len(core.waiting_txs()) == 1
    assert len(core.waiting_txs()) == 1
    core.tick(NOW + 24 * 3600 + 50)
    assert core.waiting_txs() == []
    core.close()


# ------------------------------------------------------------------------------------------------ W-3

def test_W3_a_second_entry_with_the_same_sender_and_nonce_replaces_the_first_only_with_a_higher_fee(tmp_path, base, counts):
    p, ws = rich_params(base, 2, balance=3_100_000)
    core = open_core(tmp_path, p)
    w = ws[0]
    first = w.send(p, BURN_, 30_000, p.MIN_FEE + 5, nonce=0)
    assert offer(core, "x", first).status == "accepted"
    n = counts["mldsa"]
    for fee in (p.MIN_FEE + 5, p.MIN_FEE + 4):
        r = offer(core, "x", w.send(p, BURN_, 30_001, fee, nonce=0))
        assert r.status == "too_cheap" and r.code == "REPLACE_FEE"
    assert counts["mldsa"] == n                                    # refused before any signature check
    r = offer(core, "x", w.send(p, BURN_, 30_002, p.MIN_FEE + 6, nonce=0))
    assert r.status == "accepted" and len(core.waiting_txs()) == 1 and first.encode() not in core.waiting_txs()
    core.close()


def test_W3_the_senders_later_entries_are_judged_again_on_top_of_the_replacement(tmp_path, base):
    p, ws = rich_params(base, 2, balance=3_100_000)
    core = open_core(tmp_path, p)
    w = ws[0]
    offer(core, "x", w.send(p, BURN_, 30_000, p.MIN_FEE, nonce=0))
    offer(core, "x", w.send(p, BURN_, 30_000, p.MIN_FEE, nonce=1))
    offer(core, "x", w.send(p, BURN_, 30_000, p.MIN_FEE, nonce=2))
    # a replacement of nonce 0 that spends so much that the entries after it no longer fit
    big = w.send(p, BURN_, 2_050_000, p.MIN_FEE + 1, nonce=0)
    assert offer(core, "x", big).status == "accepted"
    assert core.waiting_txs() == [big.encode()]
    core.close()


# ------------------------------------------------------------------------------------------------ W-4

def test_W4_every_signature_is_checked_once_one_more_send_to_a_list_of_5000_costs_one_check(tmp_path, base, counts):
    p, ws = rich_params(base, 320)
    core = open_core(tmp_path, p)
    k = 0
    for w in ws:
        for tx in sends(p, w, 16):
            k += 1
            if k > 5000:
                break
            assert core.offer_tx("x", tx.encode(), NOW).status == "accepted"
    assert len(core.waiting_txs()) == 5000
    assert counts["mldsa"] == 5000                                   # one for each, no more
    n = counts["mldsa"]
    new = ws[0].send(p, BURN_, 1000, p.MIN_FEE + 500, nonce=0)
    r = offer(core, "y", new)                                        # replaces nonce 0 of ws[0] (higher fee)
    assert r.status == "accepted" and counts["mldsa"] == n + 1
    core.close()


def test_W4_a_new_block_costs_no_signature_check_for_the_entries_that_stay(tmp_path, base, counts):
    p, ws = rich_params(base, 4)
    core = open_core(tmp_path, p)
    c = gchain.Chain(p)
    for w in ws:
        for tx in sends(p, w, 4):
            core.offer_tx("x", tx.encode(), NOW)
    n = counts["mldsa"]
    assert n == 16
    # a block that holds the first two entries of ws[0]
    mine = [t for t in sends(p, ws[0], 2)]
    blk = c.extend(ws[3].addr, txs=mine)
    n = counts["mldsa"]                                               # the test's own chain building is not the node's
    calls = []
    real = lib.check_tx
    import goosenode.waiting as W
    W.lib.check_tx = lambda *a, **k: (calls.append(a[3]), real(*a, **k))[1]
    try:
        core.offer_block("p", blk, NOW)
    finally:
        W.lib.check_tx = real
    assert core.tip.height == 1
    assert counts["mldsa"] - n == 2                                   # only the two of the block itself, in the block's own check
    assert len(core.waiting_txs()) == 14
    assert len(calls) == 2                                            # only the sender the block touched was judged again: its 2 left
    core.close()


# ------------------------------------------------------------------------------------------------ W-5

def test_W6_admin_entries_at_most_8_judged_in_the_order_of_their_nonce_and_they_do_not_expire(tmp_path, base):
    p, ws = rich_params(base, 2)
    admin = gchain.admin_wallet()
    core = open_core(tmp_path, p, limits=Limits(WAIT_ADMIN=3))
    e0 = admin.admin_entry(p, 0)
    e1 = admin.admin_entry(p, 1)
    e2 = admin.admin_entry(p, 2)
    e3 = admin.admin_entry(p, 3)
    r = core.offer_tx("x", e1.encode(), NOW)
    assert r.status == "rejected" and r.code == "E_ADMIN_NONCE"
    for e in (e0, e1, e2):
        assert core.offer_tx("x", e.encode(), NOW).status == "accepted"
    r = core.offer_tx("x", e3.encode(), NOW)
    assert r.status == "limited" and r.code == "ADMIN_FULL"
    core.tick(NOW + 30 * 24 * 3600)
    assert len(core.waiting_txs()) == 3
    core.close()


def test_W6_admin_entries_with_a_wrong_signature_are_refused(tmp_path, base):
    p, ws = rich_params(base, 2)
    other = gchain.Wallet.from_int(55)
    core = open_core(tmp_path, p)
    r = core.offer_tx("x", other.admin_entry(p, 0).encode(), NOW)
    assert r.code == "E_ADMIN_SIG" and r.penalty > 0
    core.close()


# ------------------------------------------------------------------------------------------------ W-7

def snap_for(core, p, export_time, base_height=0, user=1):
    return gchain.make_snapshot(p, export_time, base_height, [(user, bytes([user]) * 32, 0)], [(user, 5000, p.SCI_TEAM)])


def test_W7_one_waiting_snapshot_the_latest_export_then_the_highest_base_height_then_the_first_seen(tmp_path, base):
    p, ws = rich_params(base, 2)
    core = open_core(tmp_path, p)
    c = gchain.Chain(p)
    for i in range(10):
        core.offer_block("p", c.extend(ws[0].addr), NOW)
    t = core.tip.time
    s1 = snap_for(core, p, t - 100, 3)
    assert core.offer_snapshot("p", s1.encode(), NOW).status == "accepted"
    older = snap_for(core, p, t - 200, 5)
    r = core.offer_snapshot("p", older.encode(), NOW)
    assert r.status == "dropped" and core.waiting_snapshot() == s1.encode()
    higher = snap_for(core, p, t - 100, 4)
    assert core.offer_snapshot("p", higher.encode(), NOW).status == "accepted" and core.waiting_snapshot() == higher.encode()
    same = snap_for(core, p, t - 100, 4, user=2)
    assert core.offer_snapshot("p", same.encode(), NOW).status == "dropped" and core.waiting_snapshot() == higher.encode()
    later = snap_for(core, p, t - 50, 1)
    assert core.offer_snapshot("p", later.encode(), NOW).status == "accepted" and core.waiting_snapshot() == later.encode()
    r = core.offer_snapshot("p", b"junk", NOW)
    assert r.status == "malformed"
    r = core.offer_snapshot("p", snap_for(core, p, NOW + 10 ** 6, 0).encode(), NOW)
    assert r.status == "rejected" and r.code == "E_SNAP_TIME"
    core.close()


def test_W7_after_every_new_tip_the_snapshot_is_judged_again_and_dropped_if_it_no_longer_passes(tmp_path, base):
    p, ws = rich_params(base, 2)
    core = open_core(tmp_path, p)
    c = gchain.Chain(p)
    for i in range(10):
        core.offer_block("p", c.extend(ws[0].addr), NOW)
    t = core.tip.time
    s = snap_for(core, p, t - 100, 3)
    assert core.offer_snapshot("p", s.encode(), NOW).status == "accepted"
    # a block that carries a snapshot with a later export makes the waiting one stale (08 §4.2: the export must rise)
    s2 = snap_for(core, p, t, 4)
    blk = c.extend(ws[0].addr, snapshots=[s2])
    core.offer_block("p", blk, NOW)
    assert core.tip.height == 11 and core.waiting_snapshot() is None
    core.close()


# ------------------------------------------------------------------------------------------------ W-8 and B-5

def test_W8_entries_the_block_held_are_removed_and_the_entries_of_the_senders_it_touched_are_judged_again(tmp_path, base):
    p, ws = rich_params(base, 3, balance=3_200_000)
    core = open_core(tmp_path, p)
    c = gchain.Chain(p)
    w = ws[0]
    t = [w.send(p, BURN_, 30_000, p.MIN_FEE, nonce=i) for i in range(3)]
    for x in t:
        offer(core, "x", x)
    # the block holds nonce 0 and a send of 50,000 from nonce 1 that the waiting list never saw: the waiting nonce 1 is replaced
    other = w.send(p, BURN_, 50_000, p.MIN_FEE, nonce=1)
    blk = c.extend(ws[1].addr, txs=[t[0], other])
    core.offer_block("p", blk, NOW)
    assert core.tip.height == 1
    # nonce 2 remains valid (nonce 2 is next, the balance covers it)
    assert core.waiting_txs() == [t[2].encode()]
    core.close()


def test_B5_after_a_switch_the_entries_of_the_blocks_given_up_wait_again_without_a_signature_check(tmp_path, base, counts):
    p, ws = rich_params(base, 4)
    core = open_core(tmp_path, p)
    a = gchain.Chain(p)
    mine = sends(p, ws[0], 2)
    shared = sends(p, ws[1], 1)
    a1 = a.extend(ws[3].addr, txs=mine + shared)
    a2 = a.extend(ws[3].addr)
    core.offer_block("p", a1, NOW), core.offer_block("p", a2, NOW)
    assert core.waiting_txs() == [] and core.tip.height == 2
    # a longer chain without `mine`, with `shared` in it
    b = gchain.Chain(p)
    b1 = b.extend(ws[2].addr, txs=shared, extranonce=9)
    b2 = b.extend(ws[2].addr, extranonce=9)
    b3 = b.extend(ws[2].addr, extranonce=9)
    waiting_new = ws[3].send(p, BURN_, 1000, p.MIN_FEE, nonce=0)
    offer(core, "x", waiting_new)
    n = counts["mldsa"]
    core.offer_headers("p", [blk[:194] for blk in (b1, b2, b3)], NOW)      # a side branch comes as headers first (07 §2)
    res = [core.offer_block("p", blk, NOW) for blk in (b1, b2, b3)]
    assert core.tip.height == 3, [(r.status, r.code) for r in res]
    got = core.waiting_txs()
    assert set(got) == {mine[0].encode(), mine[1].encode(), waiting_new.encode()}
    verifies = counts["mldsa"] - n
    assert verifies == 1                                              # the one send in b1, in the block's own check; no waiting entry is checked again
    core.close()


# ------------------------------------------------------------------------------------------------ sig_checked

def test_W4_no_path_lets_sig_checked_reach_the_library_for_bytes_whose_signature_this_node_has_not_checked(tmp_path, base):
    """Every entry in the waiting list got a full check (sig_checked False) of its own bytes; a bad signature never waits.
    `Core.offer_tx` and `Waiting.offer_tx` have no `sig_checked` argument; the True calls are rejudgments of entries that wait,
    and the template's re-check of entries that wait."""
    import inspect
    import random
    import goosenode.waiting as W
    from goosenode import Core
    assert "sig_checked" not in inspect.signature(Core.offer_tx).parameters
    assert "sig_checked" not in inspect.signature(W.Waiting.offer_tx).parameters
    p, ws = rich_params(base, 6)
    core = open_core(tmp_path, p)
    full, real = set(), lib.check_tx

    def spy(pp, state, h, raw, *, view=None, sig_checked=False):
        tx = real(pp, state, h, raw, view=view, sig_checked=sig_checked)
        if not sig_checked:
            full.add(bytes(raw))
        return tx
    lib.check_tx = spy
    try:
        rng = random.Random(5)
        offered = []
        for i in range(60):
            w = ws[rng.randrange(6)]
            raw = bytearray(w.send(p, BURN_, 10 + i, p.MIN_FEE + rng.randrange(5), nonce=rng.randrange(4)).encode())
            if rng.random() < 0.5:
                raw[-1 - rng.randrange(2000)] ^= 1 << rng.randrange(8)       # a damaged signature
            offered.append(bytes(raw))
            core.offer_tx("x", bytes(raw), NOW + i)
        c = gchain.Chain(p)
        core.offer_block("p", c.extend(ws[5].addr, txs=[]), NOW)
        core.template(ws[5].addr, [], NOW)
    finally:
        lib.check_tx = real
    waiting = core.waiting_txs()
    assert waiting and all(t in full for t in waiting)
    core.close()


# ------------------------------------------------------------------------------------------------ expiry after a re-judge

def test_an_entry_taken_out_while_the_expiry_heap_is_rebuilt_still_expires():
    """`_rejudge_sender` takes a sender's entries out and puts them back; a rebuild of the expiry heap in between
    must not leave one of them without an expiry (07 §4)."""
    from types import SimpleNamespace
    from goosenode import waiting as wmod

    life = 600
    w = wmod.Waiting(SimpleNamespace(limits=SimpleNamespace(WAIT_SECONDS=life)))

    def entry(seq, nonce, seen=1000, key=b"k"):
        tx = SimpleNamespace(sender=key, nonce=nonce, fee=1)
        e = wmod.Entry(bytes([seq % 256, seq // 256]) + b"raw", tx, wmod.SEND, seen, seq)
        e.txid = ("id", seq)
        return e

    for q in range(1001):                              # sends that went again: stale tuples stay in the heap
        e = entry(q + 10, 0, key=b"s")
        w._add(e)
        w._remove(e)
    kept, back = entry(1, 1), entry(2, 0, seen=1100)      # the earlier nonce is the later entry
    w._add(kept)
    w._remove(kept)                                    # out while the sender is judged again
    w._add(back)                                       # this one grows the heap past its bound: rebuilt
    w._add(kept)                                       # comes back
    w.tick(1000 + life + 1)
    assert kept.seq not in w.by_seq and back.seq in w.by_seq     # `kept` timed out by its own time, `back` not yet
