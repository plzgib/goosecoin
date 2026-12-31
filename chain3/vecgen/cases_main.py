"""goosecoin-main's four values (06 §1) on vector networks: a payout day of 2,880 blocks, a 7-day credit window
(20,160 blocks), at least 3 science accounts with gains for a payout, and no dev share (DEV_SHARE 0: the reward
is split 20% miners, 30% goose pool, the rest to the vault, and a fee 70% goose pool, 30% burned; the dev wallet is
never paid, and every walk except main-values-spread-end includes a send with a fee). The networks are variants of
goosecoin-3-test with those four values (06 §1 "Variants for tests"): the NET_ID, the keys and the proof of work
differ from goosecoin-main, the rules that read the four values are the same.

Each network starts ten blocks before the eighth payout day (height 23,040), past one whole window, so the chain
crosses a payout day, its tidy-up (05 §2) and the window's edge (08 §6) with the real numbers (one user has bookings
just below, at, and one and two above the edge, so both the gains and the tidy-up are pinned to the exact height):

- main-values: four users with gains (one only through the window's edge, one at FLOOR_MILLI exactly, one above
  CAP_MILLI) and one 1 below the floor; the first payout's pile is taken and 1/24 of it is paid (08 §6.1).
- main-values-three: exactly MIN_ACCOUNTS (3) gains: the payout happens.
- main-values-two: two gains, one below MIN_ACCOUNTS: no gains that day, the pile waits.
- main-values-off-day: as main-values, but across height 22,920, a multiple of 120 (goosecoin-3's payout day) and
  not of 2,880: nothing is paid and nothing is tidied there.

Locked payouts drip with D = 2,880 (03 §4.3): presence counts of 0, 1, 3 and all 2,880 blocks, and entries just
inside and just outside the day.

Three more networks (issue 30, points 2 and 3):

- main-values-long: every number of goosecoin-main (ASERT too), from 10 below the eighth payout day to 4 past the
  ninth: 2,894 blocks, with the end of a vault hold, a whole vault drip and its last part, two payout days and two of
  the 24 parts of the first payout.
- main-values-spread-end: every number of goosecoin-main, from 3 below the 24th spread day (height 89,280) with
  pile.days = 1 to 3 past it, so the final part of the 24-day first-payout spread pays out and pile.days reaches 0.
- main-values-rounding: a reward that loses a third with every block, down to 0, and a send with another fee in each
  block, so that DEV_SHARE 0 is rounded at every size."""
from . import nets as N
from . import prim
from .eco import Eco
from .fmt import n, target_hex
from .scn import Scn
from goose3.chain import make_snapshot
from goose3.params import HASHED_U64, MAX, POOL, VAULT

D = 2_880
WINDOW_DAYS = 7
PAYOUT = 8 * D                      # 23,040: the eighth payout day
OFF_DAY = PAYOUT - 120              # 22,920: a payout day at 120 blocks a day, not at 2,880
MAIN = dict(DAY_BLOCKS=D, WINDOW_DAYS=WINDOW_DAYS, MIN_ACCOUNTS=3, DEV_SHARE=0,
            # the rest of goosecoin-main's column (06 §1), where SHORT has shortened values
            HOLD_BLOCKS=1_440, VAULT_DRIP_BLOCKS=2_880, REBIND_BLOCKS=20_160, SNAP_AGE_BLOCKS=240,
            ORACLE_DELAY_BLOCKS=20_160, RETARGET_WINDOW=60)


def ceil_div(a, b):
    return -(-a // b)


def main_params(h0, **over):
    from goose3.params import params_for_test, get_params
    kw = dict(N.SHORT)
    kw.update(MAIN, **over)
    # the values above are goosecoin-main's (its rehearsal network has a shorter payout day and vault, so the
    # reference is goosecoin-main itself at a sample first time and seed)
    ref = get_params("goosecoin-main", genesis_time=1_797_177_600, launch_seed=b"\x01" * 32)
    assert all(getattr(ref, k) == v for k, v in MAIN.items()), "cases_main.MAIN no longer matches goosecoin-main"
    o = N.oracle_set("public3")
    p = params_for_test(GENESIS_HEIGHT=h0, VERSION_SCHEDULE=((h0, 1),), **kw)
    return p.replace(ORACLE_K=o[0], ORACLE_KEYS=tuple(pk for pk, _ in o[1])), o


def main_net(name, gains, note, day=PAYOUT):
    """`gains` 4 (main-values), 3 or 2: how many users have a gain on the payout day. `day`: the height the chain
    crosses (the network starts ten blocks before it)."""
    H0 = day - 10
    p, o = main_params(H0)
    assert p.WINDOW_BLOCKS == 20_160 and p.CAP_MILLI == 24_192_000_000
    boundary = (day - 1) - p.WINDOW_BLOCKS              # 2,879 at the payout day (08 §6: tip - WINDOW_BLOCKS)
    floor, cap = p.FLOOR_MILLI, p.CAP_MILLI
    team = p.SCI_TEAM
    W = [N.wallet(i) for i in range(8)]
    a = {}
    # W0: mines; a locked payout with presence in all of the last D blocks (n = D at the next block)
    a[W[0].addr] = N.acc(balance=10**12, vesting=[(10**12, 10**12), (14_400, 14_400)],
                         presence=list(range(H0 - D + 1, H0 + 1)))
    # W1: presence just outside the day (p + D < h) and 3 entries inside; thresholds of n = 3
    c3 = ceil_div(5 * D * D, D + 4 * 3)
    a[W[1].addr] = N.acc(balance=10**9, vesting=[(c3 - 1, c3 - 1), (c3, c3), (c3 + 1, c3 + 1)],
                         presence=[H0 - D - 1, H0 - D, H0 - 2, H0 - 1, H0])
    # W2: no presence: 20% of orig per day, never less than 1 (n = 0, 5 * D = 14,400)
    a[W[2].addr] = N.acc(balance=10**9, vesting=[(1, 1), (14_399, 14_399), (14_400, 14_400), (14_401, 14_401)])
    # W3: one presence entry (n = 1)
    c1 = ceil_div(5 * D * D, D + 4)
    a[W[3].addr] = N.acc(balance=10**9, vesting=[(c1, c1), (10**6, 10**6)], presence=[H0 - 5])
    for i in range(4, 8):
        a[W[i].addr] = N.acc(balance=10**9)
    a[POOL] = N.acc(balance=50_000_000_007)
    a[VAULT] = N.acc(balance=80_000_000_011)

    def user(uid, w, booked):
        last = booked[-1][1]
        return N.mkuser(uid, w.addr, since=100, elig=last, booked=booked, milli=last % 1_000_000, team=team, at=booked[-1][0])

    recent = H0 - 10
    users = [
        # a gain of 5,000,000 from the booking at the window's edge (height <= boundary), not the one below it (gain
        # 6,000,000) nor the one above it (4,000,000); the tidy-up of the payout day (c = boundary + 1) keeps the
        # bookings from boundary + 1 on, not those from boundary nor only those from boundary + 2
        user(1, W[4], [(boundary - 1, 9_000_000), (boundary, 10_000_000), (boundary + 1, 11_000_000),
                       (boundary + 2, 12_000_000), (recent, 15_000_000)]),
        # the latest booking at or below the edge is an old one: then = elig at height 100 (gain 15,000,000), not the
        # one at boundary + 1 (gain 6,000,000)
        user(2, W[5], [(100, 1_000_000), (boundary + 1, 10_000_000), (recent, 16_000_000)]),
    ]
    if gains >= 3:
        # exactly FLOOR_MILLI: counts
        users.append(user(3, W[6], [(boundary, 5_000_000), (recent, 5_000_000 + floor)]))
    else:
        users.append(user(3, W[6], [(boundary, 5_000_000), (recent, 5_000_000 + floor - 1)]))
    # 1 below FLOOR_MILLI: no gain
    users.append(user(4, W[7], [(boundary, 7_000_000), (recent, 7_000_000 + floor - 1)]))
    if gains >= 4:
        # above CAP_MILLI: the gain is CAP_MILLI
        users.append(user(5, W[1], [(boundary, 0), (recent, cap + 12_345)]))
    first = N.first_state(p, o, a, users, H0, pile=(255, 0, 0))
    return N.Net(name, p, first, o, note, W)


NETS = (
    ("main-values", 4, "goosecoin-main's DAY_BLOCKS 2,880, WINDOW_DAYS 7 and MIN_ACCOUNTS 3 on goosecoin-3-test, the first "
                       "block 10 below the payout day at 23,040: four gains (the window's edge, FLOOR_MILLI exactly, above "
                       "CAP_MILLI), one 1 below the floor, the first payout's pile not taken yet (255, 0, 0)"),
    ("main-values-three", 3, "as main-values with exactly 3 gains (MIN_ACCOUNTS): the payout happens"),
    ("main-values-two", 2, "as main-values with 2 gains, one below MIN_ACCOUNTS: no gains on the payout day, the pile waits"),
)
# a network that crosses a multiple of 120 that is not a payout day at 2,880 blocks
OFF = ("main-values-off-day", 4, f"as main-values, the first block 10 below height {OFF_DAY}: a multiple of 120 and not of "
                                 "2,880, so no payout and no tidy-up there; the pile stays (255, 0, 0)")


def long_net():
    """Light accounts, so that nothing but the crossings is in the way."""
    H0 = PAYOUT - 10
    p, o = main_params(H0, ASERT_HALF_LIFE=3_600, START_TARGET=MAX >> 6, POW_LIMIT=MAX >> 4)
    from goose3.params import get_params
    ref = get_params("goosecoin-main")
    assert all(getattr(p, k) == getattr(ref, k) for k in HASHED_U64 + ("DEV_SHARE", "ASERT_HALF_LIFE"))
    edge = PAYOUT - 1 - p.WINDOW_BLOCKS
    W = [N.wallet(i) for i in range(5)]
    a = {POOL: N.acc(balance=50_000_000_007), VAULT: N.acc(balance=80_000_000_011),
         W[0].addr: N.acc(balance=10**9),
         # the hold ends at H0 + 5, the last of the 2,880 parts is paid at H0 + 2,884, both between the two payout days
         W[1].addr: N.acc(held=[(12_345_678_901, H0 + 5)]),
         # nearly drained: its last part is paid at H0 + 7; and one of less than a unit a block
         W[2].addr: N.acc(balance=1, held=[(7_000_000_003, H0 + 8 - 2_880), (2_879, H0 + 1_000)])}
    users = [N.mkuser(i + 1, W[i + 1].addr, since=100, elig=9_000_000 * (i + 1),
                      booked=[(edge, 1_000_000), (edge + 1_000 * (i + 1), 2_000_000), (H0 - 10, 9_000_000 * (i + 1))],
                      milli=9_000_000 * (i + 1), team=p.SCI_TEAM, at=H0 - 10) for i in range(4)]
    return N.Net("main-values-long", p, N.first_state(p, o, a, users, H0), o,
                 "every number of goosecoin-main (06 §1) on goosecoin-3-test, with the test keys and test proof of work; the "
                 "first block 10 below the payout day at 23,040; one vault tranche whose hold ends 5 blocks in", W)


def long_walk(w, net):
    E = Eco(w, net, "main-values-long-walk", 0, "2,894 blocks: a vault hold ends, its 2,880 parts drip to the last, two "
            "payout days (23,040 and 25,920) and two parts of the first payout's pile (03 §4.3, §4.8, 08 §6, §6.1)")
    p, W, H0 = net.p, net.wallets, net.p.GENESIS_HEIGHT
    split = [(x.addr, i + 1) for i, x in enumerate(W[1:4])]
    while E.h < PAYOUT + D + 4:
        h, kw = E.h + 1, {}
        if h % 16 == 0:
            kw["split"] = split                                         # presence for the drip of 03 §4.3
        if h == PAYOUT + 700:                                           # the second payout day has other gains
            kw["snapshots"] = [make_snapshot(p, E.chain.headers.tip_time, h - 1, [], [(1, 60_000_000, p.SCI_TEAM)], (0, 2), E.keys)]
        if h == PAYOUT + 2_000:                                         # money that came out of the vault is spent
            kw["txs"] = [W[1].send(p, W[0].addr, E.state.get(W[1].addr).balance - p.MIN_FEE, p.MIN_FEE, nonce=0)]
        # fast blocks, then slow ones, so that ASERT moves the target both ways
        E.step(time=E.chain.headers.tip_time + (22 + h % 5 if h < PAYOUT + D // 2 else 33 + h % 7), **kw)
    E.need(payout_days=2, pile_taken=1, pile_part_paid=1, held_release_block=3, held_last_drip=2, pool_payouts=2,
           vault_set_asides=2, snapshot_raise=1, sends=1)
    assert E.state.sci.pile[0] == p.SPREAD_DAYS - 2 and H0 + 5 + p.VAULT_DRIP_BLOCKS - 1 < PAYOUT + D
    E.finish()


SPREAD_END_DAY = PAYOUT + 23 * D


def spread_end_net():
    """Starts 3 blocks before the 24th spread day with pile.days = 1 (final day of the 24-day spread)."""
    H0 = SPREAD_END_DAY - 3
    p, o = main_params(H0, ASERT_HALF_LIFE=3_600, START_TARGET=MAX >> 6, POW_LIMIT=MAX >> 4)
    from goose3.params import get_params
    ref = get_params("goosecoin-main")
    assert all(getattr(p, k) == getattr(ref, k) for k in HASHED_U64 + ("DEV_SHARE", "ASERT_HALF_LIFE"))
    edge = SPREAD_END_DAY - 1 - p.WINDOW_BLOCKS
    W = [N.wallet(i) for i in range(5)]
    pile = (1, 24_000_000_007, 48_000_000_011)
    a = {POOL: N.acc(balance=30_000_000_007), VAULT: N.acc(balance=60_000_000_011),
         W[0].addr: N.acc(balance=10**9)}
    users = [N.mkuser(i + 1, W[i + 1].addr, since=100, elig=9_000_000 * (i + 1),
                      booked=[(edge, 1_000_000), (edge + 1_000 * (i + 1), 2_000_000), (H0 - 10, 9_000_000 * (i + 1))],
                      milli=9_000_000 * (i + 1), team=p.SCI_TEAM, at=H0 - 10) for i in range(4)]
    return N.Net("main-values-spread-end", p, N.first_state(p, o, a, users, H0, pile=pile), o,
                 "every number of goosecoin-main (06 §1) on goosecoin-3-test, with the test keys and test proof of work; "
                 "the first block 3 below the 24th spread day (89,280) with pile.days = 1", W)


def spread_end_walk(w, net):
    E = Eco(w, net, "main-values-spread-end-walk", 0, "6 blocks across the 24th/final day of the first-payout spread at "
            "D = 2,880 (89,280): pile.days 1 -> 0, paying the final spread allocation from the pool and vault (08 §6.1, 03 §4.3, §4.8)")
    p, W = net.p, net.wallets
    split = [(x.addr, i + 1) for i, x in enumerate(W[1:4])]
    while E.h < SPREAD_END_DAY + 3:
        h = E.h + 1
        E.step(split=split if h % 2 else ())
    E.need(payout_days=1, pile_part_paid=1, pile_last_part=1, pool_payouts=1, vault_set_asides=1)
    assert E.state.sci.pile == (0, 24_000_000_007, 48_000_000_011)
    assert not E.state.get(p.DEV_ADDR).balance
    E.finish()


FEES = tuple(range(1, 21)) + (33, 99, 101, 1_000_000, 1_000_001, 1_000_003, 1_000_009, 123_456_789, 10**12 + 7, 10**12 + 9)


def rounding_net():
    p, o = main_params(100, EMISSION_K=3, MIN_FEE=1)
    W = [N.wallet(i) for i in range(4)]
    a = {W[0].addr: N.acc(balance=p.MAX_SUPPLY - 10**9)}
    return N.Net("main-values-rounding", p, N.first_state(p, o, a, (), 100), o,
                 "main-values with EMISSION_K 3 and MIN_FEE 1, 10 GOOSE below MAX_SUPPLY, an otherwise empty state", W)


def rounding_walk(w, net):
    E = Eco(w, net, "main-values-rounding-walk", 0, "03 §3.1, §4.1 with DEV_SHARE 0: the reward is a third of what is left, so it "
            "runs from 333,333,333 to 0, and a send in each of the first blocks has another fee; the dev wallet is never paid")
    p, W = net.p, net.wallets
    fees, rewards = list(FEES), []
    while not rewards or rewards[-1]:
        rewards.append((p.MAX_SUPPLY - E.state.mined) // p.EMISSION_K)
        txs = [W[0].send(p, W[1].addr, 1, fees[0], nonce=len(FEES) - len(fees))] if fees else []
        fees = fees[1:]
        E.step(split=[(x.addr, 2**i) for i, x in enumerate(W[1:])] if len(rewards) % 2 else (), txs=txs)
    assert not fees and {r % 10 for r in rewards} == set(range(10)), "a fee or a last digit of the reward is missing"
    assert not E.state.get(p.DEV_ADDR).balance
    E.need(sends=len(FEES), reward_zero=1, reward_miners_get_0=1, reward_miners_and_pool_get_0=1, dust_to_vault=5)
    E.finish()


def later_first_height(w, ctx, p):
    """Issue 37: ASERT counts its anchor from the first block, here at height 23,030."""
    a, t0 = p.asert_anchor_height, p.GENESIS_TIME
    rows = lambda *hs: [[n(h), n(t0 + 30 * (h - p.GENESIS_HEIGHT) + (3_600 if h > a else 0)), target_hex(p.START_TARGET)] for h in hs]  # noqa: E731
    o = prim.Out(w, ctx)
    for label, note, h, blocks in (
            ("the-anchor", "block 242 from the first one, at height 23,272, takes the average rule", a, rows(*range(a - 61, a))),
            ("after-the-anchor", "ASERT, 100 blocks after the anchor and 3,600 s late: twice the anchor's target", a + 101, rows(a, a + 100))):
        o.vec("prim/target.jsonl", "next_target/main-values-long/" + label, "next_target",
              {"net": "main-values-long", "height": n(h), "blocks": blocks}, "04 §2 with a first height of 23,030: " + note)


def gen(w, ctx, nets):
    import json
    A = "main"
    for net, walk in ((long_net(), long_walk), (spread_end_net(), spread_end_walk), (rounding_net(), rounding_walk)):
        w.text(f"nets/{net.name}.json", json.dumps(net.obj, sort_keys=True, indent=1) + "\n")
        nets[net.name] = net
        ctx.objs[net.name] = net.obj
        walk(w, net)
    later_first_height(w, ctx, nets["main-values-long"].p)
    for name, gains, note, day in [n + (PAYOUT,) for n in NETS] + [OFF + (OFF_DAY,)]:
        net = main_net(name, gains, note, day)
        w.text(f"nets/{name}.json", json.dumps(net.obj, sort_keys=True, indent=1) + "\n")
        nets[name] = net
        S = Scn(w, net, f"{name}-walk")
        what = "the payout day" if day == PAYOUT else "the height (not a payout day)"
        S.note = (f"empty blocks and a split of W0 to W3 across {what} at {day} (08 §6, 08 §6.1, 03 §4.3, 05 §2), "
                  f"{gains} users with gains")
        split = [(S.W[i].addr, i + 1) for i in range(4)]
        p = net.p
        dev_before = S.state.get(p.DEV_ADDR).balance
        while S.height < day + 3:
            h = S.height + 1
            if h == day - 4:
                # a send with a fee: 70% to the goose pool, 30% burned, nothing to the dev wallet (03 §3.1)
                fee = 10 * p.MIN_FEE + 7
                tx = S.W[4].send(p, S.W[5].addr, 123_456, fee, nonce=S.state.get(S.W[4].addr).nonce)
                S.case(A, f"{name}/h{h}-send", S.build(txs=[tx]), f"03 §3.1, §4.1 with DEV_SHARE 0: a fee of {fee}, "
                       "70% to the goose pool and 30% burned; the reward without a dev part", expect="accept")
                S.extend(txs=[tx])
                continue
            if h >= day - 1:
                d = S.state.sci.pile[0]
                S.case(A, f"{name}/h{h}-empty", S.build(), f"08 §6.1, 03 §4.3: the block at height {h}; pile.days is {d} "
                       f"before it; {gains} users with gains on {what}", expect="accept")
                S.case(A, f"{name}/h{h}-split", S.build(split=split), "03 §4.1, §4.5: the same height with W0 to W3 in the "
                       "split", expect="accept")
            S.extend(split=split if h % 2 else ())
        assert S.state.get(p.DEV_ADDR).balance == dev_before, f"{name}: the dev wallet was paid"
        days = S.state.sci.pile[0]
        want = 255 if gains < 3 or day != PAYOUT else 23
        assert days == want, f"{name}: pile.days {days}, wanted {want}"
        S.covers = {"pile_days_after": str(days), "gains": str(gains)}
        S.finish()
