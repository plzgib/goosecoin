"""N-1 to N-4, N-6 to N-9: real node processes on the loopback address, chains built by the tests.
All posts come from 127.0.0.9, the nodes talk to each other from 127.0.0.1, so a node can tell the
test from its peers. The small forms run by default; the larger ones are marked slow."""
import time

import pytest

from goose3 import chain as gchain
from chains import P, a_send, copy_chain, extend, prefix, wallets
from harness import call, wait_until
from netharness import POSTER, converge, tip_id

W = wallets()
ND = ["--no-discovery"]
SLOW = pytest.mark.slow


def ids_of(nodes):
    return [n.tip() for n in nodes]


def line(net, names=("d", "c", "b", "a")):
    """Four nodes in a line, each knows only the next one: a -> b -> c -> d."""
    d = net.node(names[0]).start()
    c = net.node(names[1], peers=[d.url]).start()
    b = net.node(names[2], peers=[c.url]).start()
    a = net.node(names[3], peers=[b.url]).start()
    return a, b, c, d


@pytest.mark.parametrize("n", [40, pytest.param(300, marks=SLOW)])
def test_N1_four_nodes_in_a_line_reach_the_same_tip_and_state_root(net, n):
    c, blocks = prefix(n)
    a, b, cc, d = line(net)
    sts = a.post_blocks(blocks)
    assert sts.count("accepted") == n, sts
    last = tip_id(P, blocks[-1])
    assert converge([a, b, cc, d], n, last, 60), ids_of([a, b, cc, d])
    assert len({x.state_root() for x in (a, b, cc, d)}) == 1


@pytest.mark.parametrize("n", [120, pytest.param(300, marks=SLOW)])
def test_N2_a_fifth_node_catches_up_is_killed_and_ends_at_the_same_tip(net, n):
    c, blocks = prefix(n)
    a = net.node("a").start()
    assert a.post_blocks(blocks).count("accepted") == n
    last = tip_id(P, blocks[-1])
    e = net.node("e", peers=[a.url])
    e.start()
    seen = 0
    end = time.monotonic() + 30
    while time.monotonic() < end:
        t = e.tip()
        seen = t[0] if t else 0
        if seen >= 3:
            break
    e.kill()
    e.start()                                   # the same data folder, no repair step
    assert converge([e], n, last, 40), (seen, e.tip(), e.read_log()[-2000:])
    assert e.state_root() == a.state_root()
    print(f"N-2: killed at height {seen} of {n}")


def test_N4_a_transaction_posted_to_one_node_waits_on_all_and_goes_after_its_block(net):
    c, blocks = prefix(30)
    a, b, cc, d = line(net)
    assert a.post_blocks(blocks).count("accepted") == 30
    assert converge([a, b, cc, d], 30, tip_id(P, blocks[-1]), 30)
    tx = a_send(c, W[0])
    r = a.post_tx(tx)
    assert r["ok"] is True and r["status"] == "accepted", r
    txid = r["id"]
    t0 = time.monotonic()
    assert wait_until(lambda: all(txid in x.waiting() for x in (a, b, cc, d)), 15, 0.1), [x.waiting() for x in (a, b, cc, d)]
    print(f"N-4: on all four after {time.monotonic() - t0:.1f} s")
    blk = extend(c, 1, W[1], send=tx)[0]
    assert a.post_block(blk) == "accepted"
    assert converge([a, b, cc, d], 31, tip_id(P, blk), 30)
    assert wait_until(lambda: all(txid not in x.waiting() for x in (a, b, cc, d)), 15, 0.1)


def test_N3_two_halves_build_different_branches_and_end_on_the_one_with_more_work(net):
    base_c, base = prefix(24)
    tip0 = tip_id(P, base[-1])
    # a - b | c - d; the relay between b and c can be cut
    d = net.node("d", extra=ND).start()
    cc = net.node("c", peers=[d.url], extra=ND).start()
    relay = net.relay(cc.port)
    b = net.node("b", peers=[f"http://127.0.0.1:{relay.port}"], extra=ND).start()
    a = net.node("a", peers=[b.url], extra=ND).start()
    assert a.post_blocks(base).count("accepted") == 24
    assert converge([a, b, cc, d], 24, tip0, 30)
    relay.cut()
    # the left branch holds a send, the right one is longer
    left = copy_chain(base)
    tx = a_send(left, W[0])
    lb = extend(left, 3, W[2], tag=1, send=tx)
    right = copy_chain(base)
    rb = extend(right, 6, W[3], tag=2)
    assert a.post_blocks(lb).count("accepted") == 3
    assert d.post_blocks(rb).count("accepted") == 6
    assert converge([a, b], 27, tip_id(P, lb[-1]), 30) and converge([cc, d], 30, tip_id(P, rb[-1]), 30)
    time.sleep(1.5)                              # the halves stay as they are while cut
    assert a.tip()[0] == 27 and d.tip()[0] == 30
    relay.join()
    t0 = time.monotonic()
    assert converge([a, b, cc, d], 30, tip_id(P, rb[-1]), 40), ids_of([a, b, cc, d])
    print(f"N-3: joined, all on the longer branch after {time.monotonic() - t0:.1f} s")
    assert len({x.state_root() for x in (a, b, cc, d)}) == 1
    # the send of the branch that was given up waits again
    txid = tx.txid(P).hex()
    assert wait_until(lambda: txid in a.waiting() and txid in d.waiting(), 15, 0.1), ([x.waiting() for x in (a, b, cc, d)], txid)


def test_N8_two_nodes_find_a_block_at_the_same_height_then_one_side_finds_the_next(net):
    base_c, base = prefix(10)
    tip0 = tip_id(P, base[-1])
    x = net.node("x").start()
    y = net.node("y", peers=[x.url]).start()
    x.peers_to = y
    assert x.post_blocks(base).count("accepted") == 10
    assert converge([x, y], 10, tip0, 20)
    # x is asked about y as well: give x a way to hear y
    ca, cb = copy_chain(base), copy_chain(base)
    ba = extend(ca, 1, W[2], tag=1)[0]
    bb = extend(cb, 1, W[3], tag=2)[0]
    assert x.post_block(ba) == "accepted"
    st = y.post_block(bb)
    assert st == "accepted"
    time.sleep(1.0)
    assert {x.tip()[1], y.tip()[1]} == {tip_id(P, ba), tip_id(P, bb)}      # each keeps its own at equal work
    nxt = extend(ca, 1, W[2], tag=1)[0]
    t0 = time.monotonic()
    assert x.post_block(nxt) == "accepted"
    assert converge([x, y], 12, tip_id(P, nxt), 20), ids_of([x, y])
    print(f"N-8: both on the longer branch {time.monotonic() - t0:.1f} s after the next block")


def test_N8_the_single_competing_block_is_dropped_and_the_branch_is_taken_only_as_a_sequence(net):
    """07 §2 on the fixed core: one block alone on a stored block that is not the tip, with no
    more work than the tip, is `dropped` and not stored; its child is then `unknown_parent`, with
    `want` naming the parent. The branch is taken as one sequence of headers from the fork point;
    the answer that takes it has an empty `want` (the core fills it only when it refuses)."""
    base_c, base = prefix(10)
    x = net.node("x").start()
    assert x.post_blocks(base).count("accepted") == 10
    ca, cb = copy_chain(base), copy_chain(base)
    ba = extend(ca, 1, W[2], tag=1)[0]
    bb = extend(cb, 1, W[3], tag=2)[0]
    assert x.post_block(ba) == "accepted"
    assert x.post_block(bb) == "dropped"            # 07 §2: not more work than the tip
    nxt = extend(cb, 1, W[3], tag=2)[0]
    r = call(x.port, "POST", "/p2p/block", {"block": nxt.hex()}, source=POSTER)[2]
    assert r["status"] == "unknown_parent", r                                    # bb was not stored
    r = call(x.port, "POST", "/p2p/headers", {"headers": [nxt[:194].hex()]}, source=POSTER)[2]
    assert r["status"] == "unknown_parent" and r["want"] == [tip_id(P, bb)], r   # refused: `want` names bb
    hs = [bb[:194].hex(), nxt[:194].hex()]
    r = call(x.port, "POST", "/p2p/headers", {"headers": hs}, source=POSTER)[2]
    assert r["status"] == "accepted" and r["want"] == [], r                      # taken: `want` is empty
    r = call(x.port, "POST", "/p2p/headers", {"headers": hs}, source=POSTER)[2]
    assert r["status"] == "known" and r["want"] == [], r
    assert x.post_blocks([bb, nxt]) == ["accepted", "accepted"]
    assert x.tip() == (12, tip_id(P, nxt))


def test_N8_two_miners_at_the_same_height_then_one_branch_grows_and_every_node_follows_it(net):
    """Two miners find a block at the same height; each half of the network keeps the block it
    had first (equal work). Then the branch that lost at the seed grows by one block, at a home
    node that nobody asks. On the fixed core no node takes the competing block alone (it is
    `dropped`, its child `unknown_parent`): every node gets onto the branch only through the
    headers from the fork point as one sequence, pushed (home2 to mid, mid to pub) or fetched
    (home1 from pub), and then the bodies from the fork point on. pub has no peer, so it can
    get the first block of the branch only from a push.

        home1 -> pub (seed, alone) <- mid <- relay <- home2

    The home nodes answer /p2p/ only so that the test can hand them their miners' blocks;
    nobody has them as a peer and discovery is off, so nobody asks them."""
    base_c, base = prefix(10)
    pub = net.node("pub", alone=True, extra=ND).start()
    mid = net.node("mid", peers=[pub.url], extra=ND).start()
    home1 = net.node("home1", peers=[pub.url], extra=ND).start()
    relay = net.relay(mid.port)
    home2 = net.node("home2", peers=[f"http://127.0.0.1:{relay.port}"], extra=ND).start()
    nodes = [pub, mid, home1, home2]
    assert pub.post_blocks(base).count("accepted") == 10
    assert converge(nodes, 10, tip_id(P, base[-1]), 30), ids_of(nodes)
    relay.cut()
    ca, cb = copy_chain(base), copy_chain(base)
    a1 = extend(ca, 1, W[2], tag=1)[0]
    b1 = extend(cb, 1, W[3], tag=2)[0]
    assert home1.post_block(a1) == "accepted" and home2.post_block(b1) == "accepted"   # both miners, height 11
    assert converge([pub, mid, home1], 11, tip_id(P, a1), 20), ids_of(nodes)
    relay.join()
    time.sleep(2.0)
    assert ids_of(nodes) == [(11, tip_id(P, a1))] * 3 + [(11, tip_id(P, b1))]      # equal work: each keeps its own
    b2 = extend(cb, 1, W[3], tag=2)[0]
    t0 = time.monotonic()
    assert home2.post_block(b2) == "accepted"
    assert converge(nodes, 12, tip_id(P, b2), 30), ids_of(nodes)
    print(f"N-8: all four on the branch that grew {time.monotonic() - t0:.1f} s after its second block")
    assert len({x.state_root() for x in nodes}) == 1
    for n in (pub, mid, home1):                                                    # the reorganisation is logged
        assert "reorganisation of 1 blocks" in n.read_log(), n.name


def test_N6_a_node_whose_only_peer_is_on_another_chain_takes_nothing_and_says_so(net):
    other = net.node("other", net="goosecoin-3-rehearsal").start()
    x = net.node("x", peers=[other.url]).start()
    assert wait_until(lambda: "other_chain" in (x.status() or {}).get("alarms", []), 15, 0.1), x.status()
    s = x.status()
    assert s["height"] == "0" and s["ready"] is False
    assert call(other.port, "GET", "/p2p/info")[2]["chain_id"] != call(x.port, "GET", "/p2p/info")[2]["chain_id"]


def test_N7_a_public_node_that_missed_blocks_gets_them_through_a_home_node(net):
    c, blocks = prefix(60)
    t60 = tip_id(P, blocks[59])
    src = net.node("src").start()
    pub = net.node("pub", alone=True)
    pub.start()
    home = net.node("home", public=False, peers=[pub.url, src.url])
    home.start()
    assert pub.post_blocks(blocks[:20]).count("accepted") == 20
    assert converge([home], 20, tip_id(P, blocks[19]), 20)
    pub.stop()                                    # the public node is away for 40 blocks
    sts = src.post_blocks(blocks)
    assert set(sts) <= {"accepted", "known"}, sts          # the home node has already pushed the first 20 to it
    assert converge([home], 60, t60, 30), home.tip()
    pub.start()                                   # no peers: only the home node can bring them
    assert converge([pub, home], 60, t60, 30)
    # nothing but the home node's pushes: the public node has no peer and nobody else knows its address
    assert "no_peers" not in pub.status()["alarms"] and pub.status()["ready"] is True


def test_N9_a_node_whose_peers_all_go_away_is_not_ready_and_builds_no_template(net):
    p = net.node("p", alone=True).start()
    x = net.node("x", peers=[p.url], extra=["--silence", "4"]).start()
    assert wait_until(lambda: (x.status() or {}).get("ready") is True, 15, 0.1), x.status()
    p.kill()
    t0 = time.monotonic()
    assert wait_until(lambda: (x.status() or {}).get("ready") is False, 15, 0.1)
    assert time.monotonic() - t0 < 4 + 3
    assert "no_peers" in x.status()["alarms"]
    p.start()                                     # the first answer makes it ready again
    assert wait_until(lambda: (x.status() or {}).get("ready") is True, 20, 0.1), x.status()
    assert "no_peers" not in x.status()["alarms"]
    # a node that was started to run alone stays ready with nobody to ask
    solo = net.node("solo", alone=True, extra=["--silence", "2"]).start()
    time.sleep(4)
    assert solo.status()["ready"] is True and "no_peers" not in solo.status()["alarms"]
    lonely = net.node("lonely", extra=["--silence", "2"]).start()
    time.sleep(3)
    assert lonely.status()["ready"] is False and "no_peers" in lonely.status()["alarms"]


@SLOW
def test_N10_a_mining_node_mines_only_while_a_peer_answers_or_it_runs_alone(net):
    """`--mine`: SoloMining with the node's ready function (REVIEW-LOG N-P5, P-3). A node that has
    never heard a peer mines nothing; one whose peer answers mines and its blocks reach the peer;
    when the peer goes away it stops within the silence; a node started --alone mines.

    In the slow set: on the test network every hash meets the target, so two of these processes
    hash at full speed for the whole test, a load the timed tests of the default run should not
    have beside them (test_n_main P3 covers the same function in one process)."""
    me = W[0].addr.hex()
    lonely = net.node("lonely", extra=["--mine", me, "--silence", "2"]).start()
    p = net.node("p", alone=True).start()
    x = net.node("x", peers=[p.url], extra=["--mine", me, "--silence", "3"]).start()
    assert wait_until(lambda: int(x.status()["height"]) >= 3 and int(p.status()["height"]) >= 3, 30, 0.2), \
        (x.status(), p.status())
    p.kill()
    assert wait_until(lambda: x.status()["ready"] is False, 15, 0.2)
    time.sleep(1.5)                                    # a block found just before is still offered at the next tick
    h = x.status()["height"]
    time.sleep(3)
    assert x.status()["height"] == h and x.status()["ready"] is False
    assert lonely.status()["height"] == "0" and "no_peers" in lonely.status()["alarms"]
    solo = net.node("solo", alone=True, extra=["--mine", me]).start()
    assert wait_until(lambda: int(solo.status()["height"]) >= 3, 30, 0.2), solo.status()


@SLOW
def test_N5_a_node_that_hears_the_cheap_branch_first_ends_on_the_honest_chain(net):
    """REVIEW-LOG N-Q1 over real sockets: 100 honest blocks, then 2,881 cheap blocks (more than
    REORG_LIMIT) from a fake peer, and a longer honest run from the same point on another peer."""
    import copy
    miner = b"\x07" * 32
    c = gchain.Chain(P)
    for _ in range(100):
        c.extend(miner)
    h = copy.deepcopy(c)
    t_old = c.headers.tip_time
    first = None
    for _ in range(2881):
        if first is None and c.headers.next_target() == P.POW_LIMIT:
            first = True
        c.accept(c.build(miner, time=c.headers.tip_time + (30 if first else 60)))
    for _ in range(3001):
        h.accept(h.build(miner, time=h.headers.tip_time + 30))
    assert c.height == 2981 and h.height == 3101
    now = t_old + 95_000
    off = ["--clock-offset", str(now - int(time.time()))]
    fake = net.node("fake", alone=True, rate_scale=1000, extra=ND + off).start()
    honest = net.node("honest", alone=True, rate_scale=1000, extra=ND + off).start()
    assert fake.post_blocks(c.blocks).count("accepted") == 2981
    assert honest.post_blocks(h.blocks).count("accepted") == 3101
    x = net.node("x", peers=[fake.url], extra=ND + off).start()
    assert converge([x], 2981, tip_id(P, c.blocks[-1]), 90), (x.tip(), x.read_log()[-1500:])
    x.stop()
    x2 = net.node("x", peers=[fake.url, honest.url], extra=ND + off).start()
    assert converge([x2], 3101, tip_id(P, h.blocks[-1]), 90), (x2.tip(), x2.read_log()[-1500:])
    assert x2.state_root() == honest.state_root()
