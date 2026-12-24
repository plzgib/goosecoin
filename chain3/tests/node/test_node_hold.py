"""Brief F (blocks from the future, 07 §1, every bullet) and the lists of V-6 / D-2."""
import pytest

from goose3 import chain as gchain

import nodehelp
from nodehelp import open_core, plain_chain
from goosenode import lib
from helpers import fast


@pytest.fixture(scope="module")
def params():
    return fast()


@pytest.fixture(scope="module")
def main(params):
    return plain_chain(params, 12, sends_every=0)


def bid(core, block):
    return core._bid(block[:194])


def future_block(c, params, ahead_of, extranonce=0, tag=0):
    """A block on the chain's tip with a time `ahead_of` seconds after the tip's."""
    return c.build(nodehelp.wallets(1)[0].addr, time=c.headers.tip_time + ahead_of, extranonce=extranonce + 1000 * tag)


def test_F1_a_block_more_than_120_seconds_ahead_is_held_and_tick_connects_it_when_the_clock_has_caught_up(tmp_path, params, main):
    c, blocks = main
    core = open_core(tmp_path, params)
    t = c.headers.times
    now = t[5] + 10
    for b in blocks[:5]:
        core.offer_block("p", b, now)
    nxt = blocks[5]                                   # time t[6]: 60 s after block 5, here 50 s after `now`... still near
    far = c.headers.times[6]
    r = core.offer_block("p", nxt, far - 121)
    assert r.status == "held" and r.penalty == 0 and not r.relay
    assert core.status(bid(core, nxt)) == "held" and core.tip.height == 5
    assert core.tick(far - 121 + 0) == [] and core.tip.height == 5
    ev = core.tick(far - 120)                         # exactly FUTURE_LIMIT ahead: "more than" 120 is held, 120 is not
    assert [e.kind for e in ev] == ["tip"] and core.tip.height == 6
    assert core.status(bid(core, nxt)) == "best"
    core.close()


def test_F1_exactly_120_seconds_ahead_is_connected_at_once(tmp_path, params, main):
    c, blocks = main
    core = open_core(tmp_path, params)
    far = c.headers.times[1]
    r = core.offer_block("p", blocks[0], far - 120)
    assert r.status == "accepted" and core.tip.height == 1
    core.close()


def test_F1_a_block_is_held_only_after_its_header_passed_02_2_and_3(tmp_path, params, main):
    c, blocks = main
    core = open_core(tmp_path, params)
    from test_node_chain import bad_pow_header
    far = c.headers.times[1] - 1000
    hb = bad_pow_header(params, blocks[0])
    r = core.offer_block("p", hb + blocks[0][194:], far)
    assert r.status == "invalid_header" and r.code == "E_POW" and len(core.held) == 0
    r = core.offer_block("p", blocks[3], far)                                # an unknown parent: not held
    assert r.status == "unknown_parent" and len(core.held) == 0
    assert core.store.q("SELECT COUNT(*) FROM bodies").fetchone()[0] == 0
    core.close()


def test_F2_holding_never_marks_a_block_invalid_and_never_costs_a_peer_points(tmp_path, params, main):
    c, blocks = main
    core = open_core(tmp_path, params)
    far = c.headers.times[1]
    r = core.offer_block("p", blocks[0], far - 600)
    assert (r.status, r.penalty, r.code) == ("held", 0, None)
    r = core.offer_block("p", blocks[0], far - 600)                          # again: the same entry, one per id
    assert r.status == "known" and r.penalty == 0 and len(core.held) == 1
    assert core.status(bid(core, blocks[0])) == "held"
    core.close()


def test_F3_a_block_more_than_2_hours_ahead_is_not_kept_at_all(tmp_path, params, main):
    c, blocks = main
    core = open_core(tmp_path, params)
    far = c.headers.times[1]
    rows = core.store.q("SELECT COUNT(*) FROM headers").fetchone()[0]
    lib.POW_CALLS[0] = 0
    r = core.offer_block("p", blocks[0], far - 7201)
    assert r.status == "too_far" and r.penalty == 0 and not r.relay
    assert core.store.q("SELECT COUNT(*) FROM headers").fetchone()[0] == rows and len(core.held) == 0
    assert core.store.q("SELECT COUNT(*) FROM bodies").fetchone()[0] == 0
    assert lib.POW_CALLS[0] == 0
    r = core.offer_block("p", blocks[0], far - 7200)                          # exactly 2 hours: kept (held)
    assert r.status == "held"
    # the node can fetch the far one again later
    core.close()
    core = open_core(tmp_path, params, name="n2")
    core.offer_block("p", blocks[0], far - 7201)
    assert core.offer_block("p", blocks[0], far).status == "accepted"
    core.close()


def test_F4_at_most_64_held_blocks_one_per_id_the_one_furthest_ahead_goes_first(tmp_path, params, main):
    c = gchain.Chain(params)
    core = open_core(tmp_path, params)
    tip_time = c.headers.times[0]
    now = tip_time + 10
    sib = [future_block(c, params, 130 + 50 * i + 60, extranonce=i) for i in range(70)]       # one block at genesis + 190 .. 3640
    res = [core.offer_block("p", b, now) for b in sib[:64]]
    assert all(r.status == "held" for r in res) and len(core.held) == 64
    r = core.offer_block("p", sib[64], now)                                    # furthest ahead of all: it is the one dropped
    assert r.status == "hold_full" and len(core.held) == 64 and bid(core, sib[64]) not in core.held
    assert not core.store.has_body(bid(core, sib[64]))
    # a block that is nearer pushes the furthest one out
    near = future_block(c, params, 135, extranonce=999)
    r = core.offer_block("p", near, now)
    assert r.status == "held" and len(core.held) == 64
    assert bid(core, sib[63]) not in core.held and bid(core, near) in core.held
    assert not core.store.has_body(bid(core, sib[63]))
    # what was dropped is wanted again: it can be fetched later
    assert bid(core, sib[63]) in core.missing
    # the held blocks are connected one by one as the clock moves: the nearest first
    core.tick(now + 100)
    assert core.tip.id == bid(core, near)
    core.close()


def test_F4_a_block_dropped_from_the_hold_list_is_asked_for_only_when_it_can_connect(tmp_path, params, main):
    c = gchain.Chain(params)
    core = open_core(tmp_path, params)
    core.held.max = 1
    now = c.headers.tip_time
    core.peer_connected("p", True, now)
    near, far = (future_block(c, params, s, extranonce=s) for s in (300, 400))
    assert core.offer_block("p", near, now).status == "held"
    assert core.offer_block("p", far, now).status == "hold_full"
    assert core.wanted(now + 279) == []
    assert core.wanted(now + 280) == [(bid(core, far), ["p"])]
    core.close()


def test_F4_the_hold_list_stays_bounded_when_a_parent_connects(tmp_path, params, main):
    c = gchain.Chain(params)
    core = open_core(tmp_path, params)
    core.held.max = 1
    now = c.headers.tip_time
    other = future_block(c, params, 200, extranonce=1)
    parent = c.extend(nodehelp.wallets(1)[0].addr, time=now + 60)
    child = c.extend(nodehelp.wallets(1)[0].addr, time=now + 500)
    assert core.offer_headers("p", [parent[:194], child[:194]], now).status == "accepted"
    assert core.offer_block("p", child, now + 380).status == "pending_parent"
    assert core.offer_block("p", other, now).status == "held"                    # the clock was set back
    assert core.offer_block("p", parent, now).status == "accepted"
    assert not core.store.has_body(bid(core, child)) and bid(core, child) in core.missing
    core.close()


def test_F4_a_held_block_whose_parent_is_held_follows_it(tmp_path, params, main):
    c, blocks = main
    core = open_core(tmp_path, params)
    now = c.headers.times[0] + 10
    c2 = gchain.Chain(params)
    b1 = c2.extend(nodehelp.wallets(1)[0].addr, time=c2.headers.tip_time + 400)
    b2 = c2.extend(nodehelp.wallets(1)[0].addr, time=c2.headers.tip_time + 60)
    assert core.offer_block("p", b1, now).status == "held"
    assert core.offer_block("p", b2, now).status == "held"
    assert core.tip.height == 0
    core.tick(now + 400)
    assert core.tip.height == 2
    core.close()


def test_F4_held_blocks_survive_a_restart(tmp_path, params, main):
    c, blocks = main
    core = open_core(tmp_path, params)
    now = c.headers.times[1] - 500
    assert core.offer_block("p", blocks[0], now).status == "held"
    core.close()
    core = open_core(tmp_path, params)
    core.tick(now + 1)
    assert core.tip.height == 0 and core.status(bid(core, blocks[0])) == "held"
    core.tick(now + 500)
    assert core.tip.height == 1
    core.close()


def _peers(core, clocks, outgoing=True, now=0):
    for i, v in enumerate(clocks):
        core.peer_connected(f"o{i}", outgoing, now)
        core.peer_clock(f"o{i}", v, now)


def test_F5_the_clock_check_uses_the_middle_value_of_at_least_8_outgoing_peers(tmp_path, params):
    core = open_core(tmp_path, params)
    now = 10_000
    _peers(core, [now + 5] * 7, now=now)
    assert core.clock_warning(now) is None                                      # fewer than 8
    core.peer_connected("incoming", False, now)
    core.peer_clock("incoming", now + 5000, now)
    assert core.clock_warning(now) is None                                      # an incoming peer does not count
    core.peer_connected("o7", True, now)
    core.peer_clock("o7", now + 4000, now)
    assert core.clock_warning(now) is None                                      # middle is still within 60 s
    core.close()


def test_F5_with_an_even_number_the_lower_of_the_two_in_the_middle_and_more_than_60_seconds_is_a_warning(tmp_path, params):
    core = open_core(tmp_path, params)
    now = 10_000
    vals = [now + 61] * 4 + [now + 400] * 4                                      # middles: now+61 and now+400 -> the lower
    _peers(core, vals, now=now)
    assert core.clock_warning(now) == -61
    core.close()
    core = open_core(tmp_path, params, name="b")
    _peers(core, [now + 60] * 4 + [now + 400] * 4, now=now)
    assert core.clock_warning(now) is None                                       # exactly 60 is not "more than 60"
    core.peer_connected("late", True, now)
    core.peer_clock("late", now - 90000, now)                                    # nine peers: the middle is the fifth
    assert core.clock_warning(now) is None
    core.close()


def test_F5_a_warning_changes_nothing_else_and_the_node_goes_on_building(tmp_path, params):
    core = open_core(tmp_path, params)
    now = 10_000
    _peers(core, [now - 500] * 8, now=now)
    assert core.clock_warning(now) == 500
    ev = core.tick(now)
    assert [e.kind for e in ev] == ["clock_warning"] and ev[0].data["seconds"] == 500
    assert core.tick(now + 1) == []                                              # said once
    assert core.ready(now) is True
    core.peer_gone("o0")
    assert core.clock_warning(now) is None
    core.close()


def test_F7_what_is_kept_is_the_difference_so_a_later_clock_gives_no_warning(tmp_path, params):
    """07 §1: `their_clock - now` is kept at the moment the peer spoke; the node's clock moving on is not a difference."""
    core = open_core(tmp_path, params)
    T = 1_800_000_000
    _peers(core, [T] * 8, now=T)
    assert core.clock_warning(T) is None
    assert core.clock_warning(T + 61) is None
    assert core.clock_warning(T + 3600) is None
    assert core.tick(T + 3600) == []
    core.close()
