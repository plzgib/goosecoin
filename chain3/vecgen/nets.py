"""The networks of the vectors (generator side): each is a variant of goosecoin-3-test (06 §1) with a first
state given as a state file, and the wallets and keys its scenarios use."""
from . import fmt  # noqa: F401  (sets sys.path)
from goose3 import crypto, invariants, statefile
from goose3.chain import Wallet
from goose3.params import MAIN_NET, MAX, POOL, VAULT, params_for_test, public_oracle_keys
from goose3.state import Account, SciState, State, User
from array import array

SHORT = dict(DAY_BLOCKS=10, WINDOW_DAYS=2, HOLD_BLOCKS=30, VAULT_DRIP_BLOCKS=20,
             MIN_ACCOUNTS=1, CAP_MILLI_PER_SEC=40_000, REBIND_BLOCKS=30, SNAP_AGE_BLOCKS=12, ORACLE_DELAY_BLOCKS=20,
             START_TARGET=MAX >> 4, POW_LIMIT=MAX >> 4, RETARGET_WINDOW=6, EPOCH_BLOCKS=4_096)


def wallet(n):
    return Wallet.from_int(5000 + n)


def secret_key(secret_last):
    """(pk, sk) of the wallet secret 31 zero bytes then one byte."""
    return crypto.wallet_keys(bytes(31) + bytes([secret_last]))


def oracle_pairs(secrets):
    """[(pk, sk)] of the secrets, in ascending order of the public keys (06 §1: sorted as byte strings)."""
    return sorted(secret_key(s) for s in secrets)


# Every oracle set is 2 of 3 keys (06 §1, 08 §3.3).
ORACLE_SETS = {
    "public3": (2, [2, 3, 4]),
    "unsorted": (2, [3, 4, 5]),
}


def oracle_set(name):
    k, secrets = ORACLE_SETS[name]
    pairs = oracle_pairs(secrets)
    return k, pairs


def held_total(p, a, h):
    t = 0
    for i in range(0, len(a.held), 2):
        g, r = a.held[i], a.held[i + 1]
        if r > h:
            t += g
        else:
            t += g - g * min(p.VAULT_DRIP_BLOCKS, h - r + 1) // p.VAULT_DRIP_BLOCKS
    return t


def settle(p, st, h):
    """Set `mined` to what the state holds (03 §5 item 1) and check every invariant."""
    st.mined = sum(a.balance + sum(a.vesting[1::2]) + held_total(p, a, h) for a in st.accounts.values())
    invariants.check_state(p, st, h)
    return st


def acc(balance=0, nonce=0, pk=None, vesting=(), held=(), presence=()):
    a = Account()
    a.balance, a.nonce, a.pk = balance, nonce, pk
    a.vesting = array("Q", [x for t in vesting for x in t])
    a.held = array("Q", [x for t in held for x in t])
    a.presence = array("Q", presence)
    return a


def mkuser(uid, addr, since=0, elig=0, booked=((0, 0),), milli=0, team=0, at=0, move_to=bytes(32), move_at=0):
    return User(uid, addr, since, move_to, move_at, milli, team, at, elig,
                array("Q", [x for t in booked for x in t]))


def first_state(p, oracle, accounts=None, users=(), h=None, next_oracles=None, last_export=0, admin_nonce=0,
                pile=(255, 0, 0)):
    """A first state (a State) for the oracle set (k, pairs)."""
    k, pairs = oracle
    h = p.GENESIS_HEIGHT if h is None else h
    sci = SciState((k, tuple(pk for pk, _ in pairs)), next_oracles, last_export, list(users), pile)
    st = State.from_accounts(accounts or {}, admin_nonce=admin_nonce, sci=sci)
    return settle(p, st, h)


def deep_accounts(p, h0):
    """The accounts of the deep state: ten wallets, one with vault and pool tranches, the pool and the
    vault."""
    W = [wallet(i) for i in range(10)]
    a = {}
    # W0: a rich sender that helped mine three recent blocks
    a[W[0].addr] = acc(10 ** 12, presence=[h0 - 3, h0 - 2, h0])
    a[W[1].addr] = acc(5 * 10 ** 9, nonce=2, pk=W[1].pk)
    a[W[2].addr] = acc(100_000)
    a[W[3].addr] = acc(7_000_000, vesting=[(60_000, 50_000), (90_000, 90_000)],
                       held=[(10_000, h0 - 15), (20_000, h0 - 5), (30_000, h0 + 5), (7, h0 + 30)])
    a[W[4].addr] = acc(20_000_000)                # 0.2 GOOSE: covers the 0.01 GOOSE fee
    a[W[5].addr] = acc(10 ** 9)
    a[W[6].addr] = acc(1)
    a[W[7].addr] = acc(10 ** 9, nonce=5, pk=W[7].pk)
    a[POOL] = acc(2_000_000_000)
    a[VAULT] = acc(3_000_000_000)
    return W, a


def deep_users(p, W, h0):
    """Six science users: paid, with bookings and a rising total; one with a waiting move."""
    team = p.SCI_TEAM
    cap = p.CAP_MILLI
    u = []
    for i in range(6):
        u.append(mkuser(i + 1, W[i].addr, since=h0 - 50, elig=5_000 * (i + 1),
                        booked=[(h0 - 40, 1_000 * (i + 1)), (h0 - 8, 5_000 * (i + 1))],
                        milli=10_000 * (i + 1), team=team, at=h0 - 8))
    u[4] = mkuser(5, W[4].addr, since=h0 - 50, elig=9_000, booked=[(h0 - 40, 1_000), (h0 - 8, 9_000)], milli=777,
                  team=team, at=h0 - 8, move_to=W[8].addr, move_at=h0 + 5)
    u[5] = mkuser(6, W[5].addr, since=h0 - 31, elig=4, booked=[(h0 - 1, 4)], milli=50, team=0, at=h0 - 1)
    return u


# 32 bytes in the form of a Bitcoin block hash as explorers show it (leading zero bytes), the kind of value goosecoin-main
# takes as LAUNCH_SEED. A test value only: nothing checks it against Bitcoin.
SEED_TEST = "000000000000000000010538edbfd2d5b809a33dd83f284aeea41c6d0d96968a"


class Net:
    """One network of the vectors."""

    def __init__(self, name, p, first, oracle, note, wallets=None, extra=None):
        self.name, self.p, self.first, self.oracle, self.note = name, p, first, oracle, note
        self.wallets = wallets or []
        self.extra = extra or {}
        self.fs = statefile.write_state(p, first, p.GENESIS_HEIGHT)
        self.p = p.replace(ORACLE_K=oracle[0], ORACLE_KEYS=tuple(pk for pk, _ in oracle[1]),
                           FIRST_STATE=None if p.NET_ID == MAIN_NET else first)       # 05 §5: goosecoin-main takes none
        self.obj = fmt.net_object(name, self.p, self.fs, note)


def make(name, note, oracle="public3", deep=False, h0=0, version_schedule=None, waiting=False, net_id=None, pile=(255, 0, 0),
         **over):
    kw = dict(SHORT)
    kw.update(over)
    o = oracle_set(oracle)
    if net_id is None:
        p = params_for_test(GENESIS_HEIGHT=h0, VERSION_SCHEDULE=version_schedule or ((h0, 1),), **kw)
    else:
        from goose3.params import get_params
        p = get_params(net_id, GENESIS_HEIGHT=h0, VERSION_SCHEDULE=version_schedule or ((h0, 1),), **kw)
    p = p.replace(ORACLE_K=o[0], ORACLE_KEYS=tuple(pk for pk, _ in o[1]))
    extra = {}
    if deep:
        W, accounts = deep_accounts(p, h0)
        users = deep_users(p, W, h0)
        nxt = (2, tuple(pk for pk, _ in oracle_pairs([7, 8, 9])), h0 + 7) if waiting else None
        first = first_state(p, o, accounts, users, h0, admin_nonce=3, last_export=500, next_oracles=nxt, pile=pile)
        extra = dict(W=W)
        return Net(name, p, first, o, note, W, extra)
    first = first_state(p, o, {}, (), h0)
    return Net(name, p, first, o, note)


def build_all():
    nets = {}

    def add(net):
        nets[net.name] = net
    add(Net("goosecoin-3-test", params_for_test(), first_state(params_for_test(), oracle_set("public3"), {}, ()), oracle_set("public3"),
            "the plain test network: every value as in 06 §1, the empty first state"))
    add(make("short", "short days and windows (a payout day of 10 blocks), empty first state"))
    add(make("short-unsorted-oracles",
             "as short, with a 2-of-3 oracle set made from the wallet secrets 03, 04 and 05 (31 zero bytes then the byte); "
             "the public key of 05 sorts first, so the order of the keys is not the order of the secrets",
             oracle="unsorted"))
    add(make("deep", "short rules, the first block at height 1000 over a deep state: users, tranches; "
                     "the first payout's pile is not taken yet (255, 0, 0)", deep=True, h0=1000))
    add(make("deep-three-oracles", "as deep, with a 2-of-3 oracle set (wallet secrets 07, 08 and 09) waiting for height 1007",
             deep=True, h0=1000, waiting=True))
    add(make("late-start", "short rules, empty first state, the first block at height 77, a second version at height 90",
             h0=77, version_schedule=((77, 1), (90, 2))))
    add(make("small-limits", "short rules with small limits, so that every maximum can be tested at its edge",
             MAX_TXS=3, MAX_SPLIT=4, MAX_NEW_MEMBERS=2, MAX_SNAP_ENTRIES=4,
             MAX_SNAP_CONFIRMS=4, MAX_ORACLES=4, MAX_WEIGHT=100, MAX_BODY_BYTES=12_000, deep=True, h0=200))
    add(make("odd-economy", "short rules with other money values: MIN_FEE 1000, EMISSION_K 1000, MIN_ACCOUNTS 2, "
                            "SPREAD_DAYS 3, and the deep state halfway through the spread, pile (2, 1500000000, 2000000000)",
             deep=True, h0=300, MIN_FEE=1_000, EMISSION_K=1_000, MIN_ACCOUNTS=2, SPREAD_DAYS=3,
             pile=(2, 1_500_000_000, 2_000_000_000)))
    add(make("tiny-body", "short rules, an empty first state and MAX_BODY_BYTES = 121: three split entries fit exactly", MAX_BODY_BYTES=121))
    add(make("short-versions", "as short, with a second version at height 30: the same CHAIN_ID as short, since "
                               "VERSION_SCHEDULE is in no hash (06 §1)", version_schedule=((0, 1), (30, 2))))
    add(make("short-no-dev-share", "as short, with DEV_SHARE 0 (no dev share, as on the main networks): its own "
                                   "PARAMS_HASH and CHAIN_ID, the first state of short", DEV_SHARE=0))
    # 06 §1, §3 (issue 28): a seed of the form goosecoin-main gets at launch
    add(make("short-launch-seed", "as short-no-dev-share, with a LAUNCH_SEED (32 bytes in the form of a Bitcoin block "
                                  "hash, as goosecoin-main gets one at launch): its own PARAMS_HASH and CHAIN_ID",
             DEV_SHARE=0, LAUNCH_SEED=bytes.fromhex(SEED_TEST)))
    add(make("short-versions-three", "as short, with versions 2 at height 25 and 3 at height 60: again the CHAIN_ID of short",
             version_schedule=((0, 1), (25, 2), (60, 3))))
    from goose3.params import get_params
    rp = get_params("goosecoin-3-rehearsal")
    ro = oracle_set("public3")
    add(Net("rehearsal", rp, first_state(rp, ro, {}, (), rp.GENESIS_HEIGHT), ro,
            "NET_ID goosecoin-3-rehearsal with exactly the goosecoin-3 column of 06 §1 (the public test keys where the table says "
            "set at launch, EPOCH_BLOCKS 2,048, START_TARGET = MAX // 120,000, RandomX), the empty first state"))
    mp = get_params("goosecoin-main-rehearsal")
    add(Net("main-rehearsal", mp, first_state(mp, ro, {}, (), mp.GENESIS_HEIGHT), ro,
            "NET_ID goosecoin-main-rehearsal: goosecoin-main's column of 06 §1 (WINDOW_DAYS 7, MIN_ACCOUNTS 3, "
            "DEV_SHARE 0) with the public test keys, a short payout day and vault (DAY_BLOCKS 240, HOLD_BLOCKS 120, "
            "VAULT_DRIP_BLOCKS 240), GENESIS_TIME 1,800,000,000, the empty first state"))
    gp = get_params(MAIN_NET)
    add(Net(MAIN_NET, gp, gp.genesis_state(), (gp.ORACLE_K, [(pk, None) for pk in gp.ORACLE_KEYS]),
            "goosecoin-main itself: every value of 06 §1, its launch keys (the public keys of spec/launch-keys-mainnet.json), "
            "GENESIS_TIME and LAUNCH_SEED; its CHAIN_ID is the one of 06 §2"))
    oo = (2, oracle_pairs([7, 8, 9]))
    op = get_params(MAIN_NET, genesis_time=1_797_177_600, launch_seed=bytes.fromhex(SEED_TEST), admin_pk=secret_key(6)[0],
                    dev_addr=wallet(0).addr, oracle_keys=[pk for pk, _ in oo[1]])
    add(Net("main-own-keys", op, op.genesis_state(), oo,
            "NET_ID goosecoin-main and its values, with keys whose secrets are known here (admin 06, oracles 07, 08 and 09: 31 zero "
            "bytes then the byte), another GENESIS_TIME and LAUNCH_SEED, so another CHAIN_ID: entries signed for it can be accepted"))
    return nets
