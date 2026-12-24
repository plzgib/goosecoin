"""Vectors under NET_ID goosecoin-main itself (issue 30, point 1), on two networks of nets.py: `goosecoin-main`, the
real one, whose launch secrets nobody here has, and `main-own-keys`, the same rules with keys made here, so that an
admin entry and a snapshot can also be accepted.

No block is mined: that takes RandomX (as on `rehearsal`). The offered blocks fail a check that comes before the work."""
import copy

from . import nets as N
from . import prim
from .cases_offer import Offers
from .fmt import hx, n, target_hex
from .fmt import params_from_net
from .scn import Scn
from goose3 import codec, crypto, records
from goose3.chain import Wallet, admin_wallet, filler_keys, make_snapshot
from goose3.errors import ParamError
from goose3.hashing import address_of
from goose3.params import MAIN_NET, MAX, launch_keys, public_dev_address, public_oracle_keys, public_test_keys
from goose3.science import HOW_ASKED
from goose3.statefile import write_state

OWN = "main-own-keys"


def gen(w, ctx, nets):
    S = {}
    for name in (MAIN_NET, OWN):
        S[name] = Scn(w, nets[name], name + "-first")
        S[name].note = "no blocks: the first state of " + name
        S[name].finish()
    offers(w, S[MAIN_NET], S[OWN])
    headers(S[MAIN_NET], nets)
    o = prim.Out(w, ctx)
    signed(o, S[OWN])
    targets(o, nets[MAIN_NET].p)
    refused_nets(o, nets[MAIN_NET])


def offers(w, real, own):
    a, b = N.wallet(0), N.wallet(1)
    admin, team = Wallet(bytes(31) + b"\x06"), own.p.SCI_TEAM
    assert admin.pk == own.p.ADMIN_PK

    def snap(p, keys, signers=(0, 1), at=None):
        return make_snapshot(p, p.GENESIS_TIME if at is None else at, 0, [(1, a.addr, HOW_ASKED)], [(1, 5_000, team)], signers, keys).encode()
    O = Offers(w, own)
    O.one("tx", "accept/oracle-set", admin.oracle_set(own.p, 0, 2, filler_keys()).encode(),
          "02 §6.7: an oracle set signed by ADMIN_PK under goosecoin-main/admin", "accept")
    O.one("tx", "E_ADMIN_SIG/oracle-set-for-another-chain-id", admin.oracle_set(real.p, 0, 2, filler_keys()).encode(),
          "02 §6.7: the right key and NET_ID, signed over another CHAIN_ID", "E_ADMIN_SIG")
    O.one("tx", "E_TX_FUNDS/fresh-balances", a.send(own.p, b.addr, 1, own.p.MIN_FEE, nonce=0).encode(),
          "05 §5: goosecoin-main starts with no balance", "E_TX_FUNDS")
    O.one("snapshot", "accept/first-snapshot", snap(own.p, own.keys),
          "08 §4: the first snapshot, signed by two of the three oracles under goosecoin-main/snap", "accept")
    O.one("snapshot", "E_SNAP_SIGNERS/one-of-three", snap(own.p, own.keys, (0,)), "08 §4.2 d: two of three must sign", "E_SNAP_SIGNERS")
    O.one("snapshot", "E_SNAP_TIME/later-than-the-tip", snap(own.p, own.keys, at=own.p.GENESIS_TIME + 1),
          "08 §4.2 c: the export time is not later than the tip's time", "E_SNAP_TIME")
    O = Offers(w, real)
    O.one("tx", "E_ADMIN_SIG/oracle-set-by-the-test-admin", admin_wallet().oracle_set(real.p, 0, 2, filler_keys()).encode(),
          "02 §6.7, 06 §1: the public test key is not goosecoin-main's ADMIN_PK", "E_ADMIN_SIG")
    O.one("snapshot", "E_SNAP_SIG/snapshot-by-the-test-oracles", snap(real.p, public_oracle_keys()),
          "08 §4.2 h, 06 §1: the public test oracles are not goosecoin-main's", "E_SNAP_SIG")


def headers(S, nets):
    """The first block after the real first block, refused before its work is looked at (02 §2.1 to §2.7)."""
    p = S.p
    body = codec.Body()
    good = codec.Header(version=1, height=1, prev=p.CHAIN_ID, time=p.GENESIS_TIME + 30, target=p.START_TARGET.to_bytes(32, "big"),
                        miner=N.wallet(0).addr, body_root=codec.body_root(p, body), state_root=bytes(32))
    for label, note, code, patch in (
            ("target-one-easier", "02 §2.7, 04 §2: block 1 carries START_TARGET, MAX // 60,000 (one more here)", "E_TARGET",
             dict(target=(p.START_TARGET + 1).to_bytes(32, "big"))),
            ("target-over-the-limit", "02 §2.2: POW_LIMIT is MAX >> 8 (one more here)", "E_TARGET", dict(target=((MAX >> 8) + 1).to_bytes(32, "big"))),
            ("time-of-the-first-block", "02 §2.6: later than GENESIS_TIME", "E_TIME", dict(time=p.GENESIS_TIME)),
            ("height-2", "02 §2.4: the parent's height plus 1", "E_HEIGHT", dict(height=2)),
            ("on-the-rehearsal", "02 §2: the parent is the first block of goosecoin-main-rehearsal", "unknown_parent",
             dict(prev=nets["main-rehearsal"].p.CHAIN_ID)),
            ("on-main-own-keys", "02 §2, 06 §1: the parent is a first block with the same NET_ID and another LAUNCH_SEED, time and keys",
             "unknown_parent", dict(prev=nets[OWN].p.CHAIN_ID))):
        S.case("main", f"{MAIN_NET}/{code}/{label}", codec.encode_block(good.with_(**patch), body), note, expect=code)


def signed(o, S):
    """The other signing contexts, and the ids of a send, under goosecoin-main."""
    p, a, b = S.p, N.wallet(0), N.wallet(1)
    r = lambda q: records.sign_request(q, 7, a.addr, 99, a.pk, a.sk, (b.pk, b.sk)).encode()      # noqa: E731
    k = lambda q: records.sign_keep(q, 7, a.addr, 99, a.pk, a.sk).encode()                      # noqa: E731
    for name, note in ((OWN, "signed for this network"), (MAIN_NET, "signed for main-own-keys, offered on goosecoin-main: CHAIN_ID is signed")):
        o.vec("prim/records.jsonl", f"request/{name}", "request", {"net": name, "bytes": hx(r(p)), "current_addr": hx(b.addr)},
              "08 §10.1: a request with the agreement, " + note)
        o.vec("prim/records.jsonl", f"keep/{name}", "keep", {"net": name, "bytes": hx(k(p))}, "08 §10.2: a keep record, " + note)
    o.vec("prim/layout.jsonl", f"tx/{OWN}-send", "tx", {"net": OWN, "bytes": hx(a.send(p, b.addr, 1, p.MIN_FEE, nonce=1).encode())},
          "01 §2, §7: tx_hash and txid under the tags of goosecoin-main")


def targets(o, p):
    """04 §2 with goosecoin-main's own START_TARGET, POW_LIMIT and GENESIS_TIME."""
    a, t0, mid = p.asert_anchor_height, p.GENESIS_TIME, p.START_TARGET // 3
    on_time = [[n(h), n(t0 + 30 * h), target_hex(mid)] for h in range(1, a + 1)]
    for label, note, h, blocks in (
            ("block-2", "START_TARGET", 2, on_time[:1]),
            ("block-242", "the anchor block still takes the average rule", a, on_time[a - 62:a - 1]),
            ("block-243", "ASERT, the block after the anchor: the anchor's target", a + 1, on_time[-1:]),
            ("a-day-one-hour-late", "ASERT: 2,880 blocks after the anchor and 3,600 s late, twice the target", a + 2_881,
             on_time[-1:] + [[n(a + 2_880), n(t0 + 30 * (a + 2_880) + 3_600), target_hex(mid)]])):
        o.vec("prim/target.jsonl", f"next_target/{MAIN_NET}/{label}", "next_target",
              {"net": MAIN_NET, "height": n(h), "blocks": blocks}, "04 §2: " + note)


def refused_nets(o, net):
    """06 §1: what goosecoin-main refuses, one change at a time. Everything else in the object fits the change (the keys
    in its first state too), and the generator checks that the refusal is the one meant."""
    p = net.p
    g_admin, g_dev, g_oracles = launch_keys()
    path = "prim/net-bad.jsonl"

    def obj(first=None, oracles=None, height=None, **params):
        q = copy.deepcopy(net.obj)
        del q["out"], q["note"]
        for k, v in params.items():
            if v is None:
                del q["params"][k]
            else:
                q["params"][k] = v
        st = p.genesis_state() if first is None else first
        if oracles is not None:
            q["launch_oracles"]["keys"] = [hx(k) for k in oracles]
            st = st.from_accounts({}, 0, 0, st.sci.initial(2, oracles))
        if height is not None:
            q["genesis_height"], q["version_schedule"] = n(height), [[n(height), "1"]]
        q["first_state"] = hx(write_state(p, st, height or 0))
        return q
    assert o.vec(path, "net_bad/goosecoin-main-control-ok", "net_bad", {"net": obj()}, "06 §1: goosecoin-main as it is (control)")["ok"]
    test_oracle, own = public_oracle_keys()[0][0], list(p.ORACLE_KEYS)
    a_coin = p.genesis_state().from_accounts({N.wallet(0).addr: N.acc(1)}, 1, 0, p.genesis_state().sci)
    test, launch, state, values = "public test key", "launch key of goosecoin-3", "empty first state", "MIN_ACCOUNTS 3"
    for label, why, q in (
            ("test-admin-key", test, obj(ADMIN_PK=hx(public_test_keys()[0]))),
            ("test-dev-wallet", test, obj(DEV_ADDR=hx(public_dev_address()))),
            ("test-oracle-key", test, obj(oracles=tuple(sorted(own[:2] + [test_oracle])))),
            ("goosecoin-3-admin-key", launch, obj(ADMIN_PK=hx(g_admin))),
            ("goosecoin-3-dev-wallet", launch, obj(DEV_ADDR=hx(g_dev))),
            ("goosecoin-3-oracle-address-as-dev-wallet", launch, obj(DEV_ADDR=hx(address_of(g_oracles[1])))),
            ("goosecoin-3-oracle-key", launch, obj(oracles=tuple(sorted(own[1:] + [g_oracles[2]])))),
            ("height-1", state, obj(height=1)),
            ("first-state-with-a-coin", state, obj(first=a_coin)),
            ("day-blocks-120", values, obj(DAY_BLOCKS="120")),
            ("window-days-48", values, obj(WINDOW_DAYS="48")),
            ("min-accounts-1", values, obj(MIN_ACCOUNTS="1")),
            ("dev-share-1", "DEV_SHARE 0", obj(DEV_SHARE=None)),
            ("asert-half-life-0", "ASERT_HALF_LIFE 3,600", obj(ASERT_HALF_LIFE=None)),
            ("no-launch-seed", "LAUNCH_SEED", obj(LAUNCH_SEED=None))):
        try:
            params_from_net(q)
            raise AssertionError(label + ": accepted")
        except ParamError as e:
            assert why in str(e), (label, str(e))
        o.vec(path, "net_bad/goosecoin-main-" + label, "net_bad", {"net": q}, f"06 §1: goosecoin-main refuses this ({why})")
