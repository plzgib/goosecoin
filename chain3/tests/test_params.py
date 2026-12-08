import pytest

from goose3 import params as P
from goose3.errors import ParamError
from goose3.hashing import address_of


def test_goosecoin3_test_values():
    p = P.params_for_test()
    assert p.NET_ID == "goosecoin-3-test" and p.POW_ALGO == 2
    assert p.START_TARGET == P.MAX >> 11 and p.POW_LIMIT == P.MAX >> 8
    assert p.GENESIS_TIME == 1_800_000_000
    assert p.WINDOW_BLOCKS == 5760 and p.CAP_MILLI == 6_912_000_000      # 06 §1 derived values
    assert p.GENESIS_HEIGHT == 0 and p.VERSION_SCHEDULE == ((0, 1),)
    assert (p.SCI_TEAM, p.MAX_SNAP_ENTRIES, p.MAX_SNAP_CONFIRMS, p.MAX_ORACLES) == (79, 2048, 2048, 8)
    assert (p.ORACLE_DELAY_BLOCKS, p.REBIND_BLOCKS, p.SNAP_AGE_BLOCKS, p.ORACLE_K) == (20160, 20160, 240, 2)
    assert len(p.ORACLE_KEYS) == 3 and list(p.ORACLE_KEYS) == sorted(p.ORACLE_KEYS)
    assert p.MAX_SPLIT == 1024 and p.MAX_TXS == 80 and p.SPREAD_DAYS == 24
    # g, 2026-12-02: 10,000,000 GOOSE, 30-second blocks, a 3-year half-life, and the block counts doubled
    assert (p.MAX_SUPPLY, p.EMISSION_K, p.BLOCK_TIME) == (10 ** 15, 4_549_684, 30)
    assert (p.RETARGET_WINDOW, p.DAY_BLOCKS, p.EPOCH_BLOCKS, P.REORG_LIMIT) == (60, 120, 4_096, 2_880)
    assert (p.HOLD_BLOCKS, p.VAULT_DRIP_BLOCKS) == (1_440, 2_880)                  # 12-hour hold, 24 hours of drip (g, 2026-12-04)
    for gone in ("TREASURY", "DEV_FUND_PCT", "MATURE_BLOCKS", "TAX_MAX_PPM", "LOT_BUCKET"):     # removed on 2026-12-01
        assert not hasattr(p, gone), gone


def test_public_test_key_is_the_one_secret():
    pk, sk, addr = P.public_test_keys()
    p = P.params_for_test()
    assert p.ADMIN_PK == pk and len(pk) == 1312


def test_public_oracle_keys_are_the_secrets_2_3_4_in_ascending_order():
    keys = P.public_oracle_keys()
    assert [k for k, _ in keys] == sorted(k for k, _ in keys) and len(keys) == 3
    from goose3 import crypto
    assert {k for k, _ in keys} == {crypto.wallet_keys(bytes(31) + bytes([i]))[0] for i in (2, 3, 4)}
    assert tuple(k for k, _ in keys) == P.params_for_test().ORACLE_KEYS


def test_goosecoin3_launch_values_are_required_and_the_test_keys_are_refused():
    if P.LAUNCH_GENESIS_TIME is None:
        with pytest.raises(ParamError):
            P.get_params("goosecoin-3")
    pk, _, addr = P.public_test_keys()
    other = bytes([5]) * 1312
    okeys = [bytes([i]) * 1312 for i in (7, 8, 9)]
    launch = dict(admin_pk=other, genesis_time=5, oracle_keys=okeys, dev_addr=bytes([6]) * 32)
    ok = P.get_params("goosecoin-3", **launch)
    assert ok.DEV_ADDR == bytes([6]) * 32
    assert ok.POW_ALGO == 1 and ok.START_TARGET == P.MAX // 60_000
    assert ok.GENESIS_HEIGHT == 0 and ok.VERSION_SCHEDULE == ((0, 1),) and ok.ORACLE_KEYS == tuple(okeys)
    # goosecoin-3 starts fresh: height 0 and the empty first state only (05 §5)
    assert P.get_params("goosecoin-3", **launch, genesis_height=0).GENESIS_HEIGHT == 0
    with pytest.raises(ParamError):
        P.get_params("goosecoin-3", **launch, genesis_height=77)
    with pytest.raises(ParamError):
        P.get_params("goosecoin-3", **launch, first_state=b"x")
    # nor by an override or replace(): the rule is in the constraints too
    with pytest.raises(ParamError):
        P.get_params("goosecoin-3", **launch, GENESIS_HEIGHT=5, VERSION_SCHEDULE=((5, 1),))
    with pytest.raises(ParamError):
        ok.replace(GENESIS_HEIGHT=5, VERSION_SCHEDULE=((5, 1),))
    # GENESIS_TIME must be given (and is not 0); the launch keys are built in (spec/launch-keys.json)
    if P.LAUNCH_GENESIS_TIME is None:
        with pytest.raises(ParamError):
            P.get_params("goosecoin-3", **{k: v for k, v in launch.items() if k != "genesis_time"})
    with pytest.raises(ParamError):
        P.get_params("goosecoin-3", **{**launch, "genesis_time": 0})
    built_in = P.get_params("goosecoin-3", genesis_time=5)
    admin, dev, oracles = P.launch_keys()
    assert (built_in.ADMIN_PK, built_in.DEV_ADDR, built_in.ORACLE_KEYS) == (admin, dev, oracles)
    with pytest.raises(ParamError):
        P.get_params("goosecoin-3", **{**launch, "admin_pk": pk})
    # the public dev address and the public test key's address are refused as the dev wallet (06 §1)
    for bad in (P.public_dev_address(), addr, bytes(31) + b"\x01", bytes([6]) * 31):
        with pytest.raises(ParamError):
            P.get_params("goosecoin-3", **{**launch, "dev_addr": bad})
    # any one of the three public oracle keys is refused too (06 §1)
    for pub, _ in P.public_oracle_keys():
        with pytest.raises(ParamError):
            P.get_params("goosecoin-3", **{**launch, "oracle_keys": sorted([pub, okeys[1], okeys[2]])})


def _five_public_keys():
    """The five public test keys of 06 §1, made here from their secrets."""
    from goose3 import crypto
    names = ("test admin key", "public dev key", "test oracle key 1", "test oracle key 2", "test oracle key 3")
    secrets = (P.TEST_SECRET, P.DEV_SECRET) + P.ORACLE_SECRETS
    return [(n, crypto.wallet_keys(s)[0]) for n, s in zip(names, secrets)]


_CLEAN_LAUNCH = dict(admin_pk=bytes([5]) * 1312, genesis_time=5, dev_addr=bytes([6]) * 32,
                     oracle_keys=[bytes([i]) * 1312 for i in (7, 8, 9)])


def test_the_public_list_holds_all_five_keys_and_their_addresses():
    pks, addrs = P.public_test_keys_and_addresses()
    assert len(set(pks)) == 5 and len(set(addrs)) == 5
    for _, pk in _five_public_keys():
        assert pk in pks and address_of(pk) in addrs


def test_clean_launch_values_and_the_test_networks_still_load():
    P.get_params("goosecoin-3", **_CLEAN_LAUNCH)
    P.get_params("goosecoin-3-test")
    P.get_params("goosecoin-3-rehearsal")


@pytest.mark.parametrize("role", ["admin", "dev", "oracle 0", "oracle 1", "oracle 2"])
@pytest.mark.parametrize("which", range(5))
def test_every_public_key_is_refused_in_every_role(role, which):
    # 06 §1: none of the five public keys or their addresses, in any role
    _, pk = _five_public_keys()[which]
    launch = dict(_CLEAN_LAUNCH)
    if role == "admin":
        launch["admin_pk"] = pk
    elif role == "dev":
        launch["dev_addr"] = address_of(pk)
    else:
        keys = list(launch["oracle_keys"])
        keys[int(role[-1])] = pk
        launch["oracle_keys"] = sorted(keys)
    with pytest.raises(ParamError, match="goosecoin-3 must not use a public test key"):
        P.get_params("goosecoin-3", **launch)


def test_rehearsal_has_goosecoin3_values_and_the_test_key():
    r = P.get_params("goosecoin-3-rehearsal")
    t = P.params_for_test()
    assert r.POW_ALGO == 1 and r.START_TARGET == P.MAX // 60_000
    assert r.ADMIN_PK == t.ADMIN_PK
    assert r.CHAIN_ID != t.CHAIN_ID


@pytest.mark.parametrize("kw", [
    dict(HOLD_BLOCKS=0), dict(DAY_BLOCKS=0), dict(WINDOW_DAYS=0), dict(VAULT_DRIP_BLOCKS=0),
    dict(EMISSION_K=0), dict(RETARGET_WINDOW=0), dict(EPOCH_BLOCKS=0),
    dict(MIN_ACCOUNTS=0), dict(FLOOR_MILLI=0), dict(BLOCK_TIME=0),
    dict(SPREAD_DAYS=0), dict(SPREAD_DAYS=255),
    dict(START_TARGET=0), dict(START_TARGET=(P.MAX >> 8) + 1), dict(POW_LIMIT=P.MAX + 1),
    dict(MAX_WEIGHT=1 << 32),
    # 06 §1, the grown list
    dict(FLOOR_MILLI=6_912_000_001), dict(MAX_NEW_MEMBERS=1025),
    dict(MAX_SPLIT=1 << 32), dict(MAX_SNAP_ENTRIES=1 << 32), dict(MAX_SNAP_CONFIRMS=1 << 32),
    dict(MAX_TXS=1 << 32),
    dict(POW_ALGO=0), dict(POW_ALGO=3), dict(EPOCH_BLOCKS=2_880), dict(EPOCH_BLOCKS=1),
    dict(NET_ID="x" * 250),
])
def test_constraints_are_enforced_at_start(kw):
    with pytest.raises(ParamError):
        P.params_for_test(**kw)


def test_constraint_edges_of_the_grown_list_are_accepted():
    P.params_for_test(FLOOR_MILLI=6_912_000_000)                    # equal to CAP_MILLI
    P.params_for_test(MAX_NEW_MEMBERS=1024)                         # equal to MAX_SPLIT
    P.params_for_test(MAX_WEIGHT=(1 << 32) - 1, MAX_SPLIT=(1 << 32) - 1, MAX_TXS=(1 << 32) - 1)
    P.params_for_test(EPOCH_BLOCKS=2_881)                           # REORG_LIMIT (2,880) < EPOCH_BLOCKS
    assert P.REORG_LIMIT == 2_880
    P.params_for_test(NET_ID="x" * 200)


def test_constraint_edges_are_accepted():
    P.params_for_test(SPREAD_DAYS=1, START_TARGET=P.MAX >> 8)
    P.params_for_test(SPREAD_DAYS=254)
    P.params_for_test(POW_LIMIT=P.MAX, START_TARGET=P.MAX)


def test_shortened_parameters_change_chain_id():
    a = P.params_for_test()
    b = P.params_for_test(HOLD_BLOCKS=100, VAULT_DRIP_BLOCKS=100, SPREAD_DAYS=5, DAY_BLOCKS=10)
    assert a.CHAIN_ID != b.CHAIN_ID and a.PARAMS_HASH != b.PARAMS_HASH


def test_version_schedule():
    p = P.params_for_test(VERSION_SCHEDULE=((0, 1), (100, 2), (500, 3)))
    assert [p.version_at(h) for h in (0, 99, 100, 499, 500, 10**9)] == [1, 1, 2, 2, 3, 3]
    for bad in (((1, 1),), ((0, 1), (0, 2)), ((0, 2), (5, 2)), ()):
        with pytest.raises(ParamError):
            P.params_for_test(VERSION_SCHEDULE=bad)
    # the schedule is not part of the first block (06 §3)
    assert p.CHAIN_ID == P.params_for_test().CHAIN_ID


def test_reserved_addresses():
    assert P.BURN == bytes(32) and P.POOL == bytes(31) + b"\x01" and P.VAULT == bytes(31) + b"\x02"
    assert P.is_reserved(bytes(31) + b"\xff") and not P.is_reserved(b"\x01" + bytes(31))


def test_first_block_fields():
    import struct
    p = P.params_for_test()
    h = p.genesis_header
    assert len(h) == 194
    assert struct.unpack("<H", h[0:2])[0] == 1 and h[2:10] == bytes(8) and h[10:42] == bytes(32)
    assert struct.unpack("<Q", P.params_for_test(GENESIS_HEIGHT=9, VERSION_SCHEDULE=((9, 1),)).genesis_header[2:10])[0] == 9
    assert struct.unpack("<Q", h[42:50])[0] == p.GENESIS_TIME
    assert int.from_bytes(h[50:82], "big") == p.START_TARGET
    assert h[82:114] == bytes(32) and h[114:146] == p.PARAMS_HASH
    assert h[146:178] == p.genesis_state_root and h[178:194] == bytes(16)
    assert p.CHAIN_ID == p.H("block", h)


def test_params_hash_order_and_content():
    import struct
    p = P.params_for_test()
    data = b"".join(struct.pack("<Q", getattr(p, n)) for n in P.HASHED_U64)
    assert len(P.HASHED_U64) == 27 and len(data) == 27 * 8 and P.HASHED_U64[-1] == "SPREAD_DAYS"     # 06 §3
    data += bytes([2]) + p.START_TARGET.to_bytes(32, "big") + p.POW_LIMIT.to_bytes(32, "big")
    data += p.H("admin-key", p.ADMIN_PK)
    data += p.DEV_ADDR                                                       # g, 2026-12-02: the dev wallet
    assert p.DEV_ADDR == P.public_dev_address()
    assert p.PARAMS_HASH == p.H("params", data)
    # every hashed value matters
    for name in P.HASHED_U64:
        if name in ("MAX_WEIGHT", "MAX_ORACLES", "SPREAD_DAYS"):
            continue
        q = P.params_for_test(**{name: getattr(p, name) + 1})
        assert q.PARAMS_HASH != p.PARAMS_HASH, name
    assert P.params_for_test(START_TARGET=p.START_TARGET + 1).PARAMS_HASH != p.PARAMS_HASH
    assert P.params_for_test(POW_LIMIT=p.POW_LIMIT + 1).PARAMS_HASH != p.PARAMS_HASH
    assert P.params_for_test(SPREAD_DAYS=23).PARAMS_HASH != p.PARAMS_HASH
    assert P.params_for_test(ADMIN_PK=bytes(1312)).PARAMS_HASH != p.PARAMS_HASH
    assert P.params_for_test(MAX_ORACLES=7).PARAMS_HASH != p.PARAMS_HASH
    assert P.params_for_test(DEV_ADDR=bytes([9]) * 32).PARAMS_HASH != p.PARAMS_HASH
    assert P.params_for_test(GENESIS_TIME=5).PARAMS_HASH == p.PARAMS_HASH      # time is in the header, not in the hash
    assert P.params_for_test(GENESIS_TIME=5).CHAIN_ID != p.CHAIN_ID


def test_pinned_chain_id_of_goosecoin_3_test():
    """Pinned so that a port can check itself against it (06 §2 asks for the constant)."""
    p = P.params_for_test()
    assert p.CHAIN_ID.hex() == PINNED_CHAIN_ID
    assert p.PARAMS_HASH.hex() == PINNED_PARAMS_HASH
    assert p.genesis_state_root.hex() == PINNED_GENESIS_STATE_ROOT


def _spec_06_section_2_tables():
    """The constants tables of 06 §2 by network ("The constants of NET, ..." then the rows)."""
    import pathlib
    text = (pathlib.Path(__file__).resolve().parents[2] / "spec" / "06-parameters.md").read_text()
    sec = text[text.index("\n## 2. The first block"):text.index("\n## 3.")]
    rows = {"`PARAMS_HASH`": "params_hash", "root of the first state": "root", "`CHAIN_ID`": "chain_id"}
    out, net = {}, None
    for line in sec.splitlines():
        if line.startswith("The constants of "):
            net = line[len("The constants of "):].replace(":", ",").replace(" ", ",").split(",")[0].strip("`")
            continue
        cells = [c.strip() for c in line.split("|")]
        if len(cells) == 4 and cells[0] == cells[3] == "":
            v = cells[2].strip("`")
            if len(v) == 64 and all(c in "0123456789abcdefABCDEF" for c in v):
                assert cells[1] in rows, f"unknown row {cells[1]!r} in 06 §2"
                assert net is not None, "a constants table names its network first"
                out.setdefault(net, {})[rows[cells[1]]] = v
    return out


def test_the_reference_computes_the_constants_published_in_06_section_2():
    """The Rust program pins the same tables (goose-rules `pinned`); both are compared with the rulebook
    so the twins cannot drift apart. goosecoin-3 is published at launch, not before."""
    tables = _spec_06_section_2_tables()
    launched = ["goosecoin-3"] if P.LAUNCH_GENESIS_TIME is not None else []
    main = ["goosecoin-main"] if P.MAIN_GENESIS_TIME is not None else []
    assert sorted(tables) == sorted(launched + main + ["goosecoin-3-rehearsal", "goosecoin-3-test", "goosecoin-3-xmrig",
                                                       "goosecoin-main-rehearsal"])
    for net, t in tables.items():
        p = P.get_params(net)
        assert p.PARAMS_HASH.hex() == t["params_hash"], net
        assert p.genesis_state_root.hex() == t["root"], net
        assert p.CHAIN_ID.hex() == t["chain_id"], net
    assert tables["goosecoin-3-test"] == {
        "params_hash": PINNED_PARAMS_HASH, "root": PINNED_GENESIS_STATE_ROOT, "chain_id": PINNED_CHAIN_ID}


def test_genesis_state_root_from_the_text_alone():
    """05 §5 and 08 §7 worked out here by hand, with hashlib only: the empty first state with the launch
    oracle set (k 2, three keys) and no users."""
    import hashlib
    import struct
    p = P.params_for_test()

    def Hh(kind, data):
        tag = b"goosecoin-3-test/" + kind.encode()
        return hashlib.sha3_256(bytes([len(tag)]) + tag + data).digest()
    keys = b"".join(k for k, _ in P.public_oracle_keys())
    oracle_hash = Hh("oracles", bytes([2, 3]) + keys + b"\x00")
    users_hash = Hh("sci-users", struct.pack("<I", 0))
    ext = Hh("ext", oracle_hash + struct.pack("<Q", 0) + bytes([255]) + bytes(16) + users_hash)     # pile (255, 0, 0)
    root = Hh("state", struct.pack("<QQ", 0, 0) + ext + struct.pack("<Q", 0))
    assert p.genesis_state_root == root


PINNED_CHAIN_ID = "7d272681a63705b1763e437010fb3d9c351d1689f5e3af48a7fca60927110bf6"
PINNED_PARAMS_HASH = "8e637d1a305871ee886ec4ccc7e210d81e8b4ab9a31a318b8b126e1ea1006a4b"
PINNED_GENESIS_STATE_ROOT = "c19224b413fce6474237f0339733d4722361a4aa96bb5f204cbfeca2e8c5ea59"


def test_the_launch_keys_file_is_public_and_well_formed():
    import json
    import os
    path = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))),
                        "spec", "launch-keys.json")
    with open(path, encoding="utf-8") as f:
        d = json.load(f)
    # public keys only: no field may hold a secret or a seed
    assert not any(w in k for k in d for w in ("secret", "seed", "sk", "private"))
    admin, dev, oracles = P.launch_keys()
    assert len(admin) == 1312 and len(dev) == 32 and [len(k) for k in oracles] == [1312] * 3
    assert list(oracles) == sorted(oracles) and len(set(oracles)) == 3
    assert len({admin, *oracles}) == 4                      # no key in two roles
    assert not P.is_reserved(dev) and dev not in {address_of(k) for k in (admin, *oracles)}
    pks, addrs = P.public_test_keys_and_addresses()
    assert admin not in pks and dev not in addrs and not set(oracles) & set(pks)


def test_the_rust_launch_keys_match_the_file():
    # node/crates/goose-rules/src/launch.rs is written from spec/launch-keys.json; they must agree
    import subprocess
    import sys
    import os
    tool = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))),
                        "node", "tools", "launch_keys.py")
    r = subprocess.run([sys.executable, "-I", tool, "--check"], capture_output=True, text=True)
    assert r.returncode == 0, r.stdout + r.stderr
