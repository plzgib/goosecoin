"""06 §1, §2: goosecoin-main, the main chain, and goosecoin-main-rehearsal, in the Python reference. The Rust rules
check the same (node/crates/goose-rules/tests/mainnet.rs), and the constants of goosecoin-main at a given first time
are written in both, so the two cannot drift apart."""
import json
import pathlib

import pytest

from goose3 import params as P
from goose3.errors import ParamError
from goose3.hashing import address_of

T = 1_797_177_600            # 2026-12-13 16:00:00 UTC, a first time for tests
# a LAUNCH_SEED for tests, in the form of a Bitcoin block hash (issue 28); the real one is set with the launch pin
S = bytes.fromhex("000000000000000000010538edbfd2d5b809a33dd83f284aeea41c6d0d96968a")
MAIN_AT_T = ("573df7d9544cffc5f708a12e5d985c07c9c9e5ab3973ccbe77760f4f330bb7a9",
             "0a9cee557b125556a80f16bcc849a3454866e6068fe1006a7ed8c6736255d583",
             "c1c62d9821ae34912391fa6ef7855935d78b1555a44fad06d3e5b10601d0a7a1")
SPEC = pathlib.Path(__file__).resolve().parents[2] / "spec"


def main(**kw):
    kw.setdefault("genesis_time", T)
    kw.setdefault("launch_seed", S)
    return P.get_params("goosecoin-main", **kw)


def test_goosecoin_main_has_its_keys_and_three_values():
    p = main()
    d = json.loads((SPEC / "launch-keys-mainnet.json").read_text())
    assert p.ADMIN_PK.hex() == d["admin_pk"] and p.DEV_ADDR.hex() == d["dev_addr_hex"]
    assert [k.hex() for k in p.ORACLE_KEYS] == d["oracle_keys"] == sorted(d["oracle_keys"])
    assert (p.DAY_BLOCKS, p.WINDOW_DAYS, p.MIN_ACCOUNTS, p.SPREAD_DAYS) == (2_880, 7, 3, 24)
    assert (p.DEV_SHARE, P.get_params("goosecoin-3").DEV_SHARE) == (0, 1)     # no dev share (g, 2026-12-08)
    assert (p.WINDOW_BLOCKS, p.CAP_MILLI) == (20_160, 24_192_000_000)
    assert (p.GENESIS_HEIGHT, p.HEADER_FORMAT, p.POW_ALGO, p.ORACLE_K) == (0, 1, 1, 2)
    g = P.get_params("goosecoin-3")
    for name in P.HASHED_U64:
        if name not in ("DAY_BLOCKS", "WINDOW_DAYS", "MIN_ACCOUNTS"):
            assert getattr(p, name) == getattr(g, name), name
    assert (p.START_TARGET, p.POW_LIMIT) == (g.START_TARGET, g.POW_LIMIT)


def test_goosecoin_main_constants_at_a_given_time():
    p = main()
    assert (p.PARAMS_HASH.hex(), p.genesis_state_root.hex(), p.CHAIN_ID.hex()) == MAIN_AT_T


def test_goosecoin_main_needs_its_first_time():
    if P.MAIN_GENESIS_TIME is None:
        with pytest.raises(ParamError, match="GENESIS_TIME"):
            P.get_params("goosecoin-main")
    with pytest.raises(ParamError, match="GENESIS_TIME"):
        main(genesis_time=0)


def test_goosecoin_main_refuses_the_public_test_keys():
    pks, addrs = P.public_test_keys_and_addresses()
    for pk, addr in zip(pks, addrs):
        with pytest.raises(ParamError, match="public test key"):
            main(admin_pk=pk)
        with pytest.raises(ParamError, match="public test key"):
            main(dev_addr=addr)
        keys = list(main().ORACLE_KEYS)
        for slot in range(3):
            o = sorted(keys[:slot] + [pk] + keys[slot + 1:])
            with pytest.raises(ParamError, match="public test key"):
                main(oracle_keys=o)


def test_goosecoin_main_refuses_the_launch_keys_of_goosecoin_3():
    admin, dev, oracles = P.launch_keys()
    for k in (admin,) + tuple(oracles):
        with pytest.raises(ParamError, match="launch key of goosecoin-3"):
            main(admin_pk=k)
        with pytest.raises(ParamError, match="launch key of goosecoin-3"):
            main(dev_addr=address_of(k))
        keys = list(main().ORACLE_KEYS)
        for slot in range(3):
            with pytest.raises(ParamError, match="launch key of goosecoin-3"):
                main(oracle_keys=sorted(keys[:slot] + [k] + keys[slot + 1:]))
    with pytest.raises(ParamError, match="launch key of goosecoin-3"):
        main(dev_addr=dev)


@pytest.mark.parametrize("name,value", [("DAY_BLOCKS", 120), ("WINDOW_DAYS", 48), ("MIN_ACCOUNTS", 25), ("MIN_ACCOUNTS", 1)])
def test_goosecoin_main_values_are_fixed(name, value):
    with pytest.raises(ParamError, match="MIN_ACCOUNTS 3"):
        main(**{name: value})


def test_goosecoin_main_starts_empty_at_height_0_with_header_format_1():
    with pytest.raises(ParamError, match="empty first state"):
        main(genesis_height=5)
    with pytest.raises(ParamError, match="empty first state"):
        main(first_state=main().genesis_state())
    with pytest.raises(ParamError, match="HEADER_FORMAT 1"):
        main(HEADER_FORMAT=2)
    with pytest.raises(ParamError, match="DEV_SHARE 0"):
        main(DEV_SHARE=1)


def test_goosecoin_main_rehearsal_has_the_main_values_and_the_test_keys():
    r = P.get_params("goosecoin-main-rehearsal")
    m = main()
    for name in P.HASHED_U64:
        want = P.MAIN_REHEARSAL_SHORT.get(name, getattr(m, name))
        assert getattr(r, name) == want, name
    pk, _, _ = P.public_test_keys()
    assert r.ADMIN_PK == pk and r.DEV_ADDR == P.public_dev_address()
    assert r.ORACLE_KEYS == tuple(k for k, _ in P.public_oracle_keys())
    assert (r.GENESIS_TIME, r.GENESIS_HEIGHT, r.HEADER_FORMAT) == (P.MAIN_REHEARSAL_GENESIS_TIME, 0, 1)


def test_only_the_rehearsal_has_the_short_payout_day_and_goosecoin_main_is_unchanged():
    # g, 2026-12-08: a short rehearsal (2-hour payout day, 1-hour hold, 2 hours of drip); goosecoin-main keeps
    # its one-day payout day and vault, and its PARAMS_HASH, first root and CHAIN_ID at T are the same as before
    assert P.MAIN_REHEARSAL_SHORT == dict(DAY_BLOCKS=240, HOLD_BLOCKS=120, VAULT_DRIP_BLOCKS=240)
    r, m = P.get_params("goosecoin-main-rehearsal"), main()
    assert (r.DAY_BLOCKS, r.HOLD_BLOCKS, r.VAULT_DRIP_BLOCKS, r.WINDOW_BLOCKS) == (240, 120, 240, 1_680)
    assert (m.DAY_BLOCKS, m.HOLD_BLOCKS, m.VAULT_DRIP_BLOCKS, m.WINDOW_BLOCKS) == (2_880, 1_440, 2_880, 20_160)
    assert (m.PARAMS_HASH.hex(), m.genesis_state_root.hex(), m.CHAIN_ID.hex()) == MAIN_AT_T
    assert r.PARAMS_HASH != m.PARAMS_HASH
    for net in ("goosecoin-3", "goosecoin-3-rehearsal", "goosecoin-3-xmrig"):
        p = P.get_params(net, genesis_time=T) if net == "goosecoin-3" else P.get_params(net)
        assert (p.DAY_BLOCKS, p.HOLD_BLOCKS, p.VAULT_DRIP_BLOCKS) == (120, 1_440, 2_880), net


def test_no_two_networks_share_an_id_or_a_signing_context():
    nets = [P.get_params(n, genesis_time=T) for n in ("goosecoin-3", "goosecoin-3-rehearsal", "goosecoin-main-rehearsal")]
    nets.append(main())
    for i, a in enumerate(nets):
        for b in nets[i + 1:]:
            assert a.CHAIN_ID != b.CHAIN_ID and a.PARAMS_HASH != b.PARAMS_HASH
            assert a.CTX_TX != b.CTX_TX and a.CTX_SNAP != b.CTX_SNAP


def test_goosecoin_main_needs_its_launch_seed():
    """Issue 28: a value nobody knew before launch day is in the first block, so no block can be mined early."""
    if P.MAIN_LAUNCH_SEED is None:
        with pytest.raises(ParamError, match="LAUNCH_SEED"):
            P.get_params("goosecoin-main", genesis_time=T)
    with pytest.raises(ParamError, match="LAUNCH_SEED"):
        main(launch_seed=bytes(32))
    with pytest.raises(ParamError, match="32 bytes"):
        main(launch_seed=S[:31])


def test_the_launch_seed_is_in_the_first_block():
    a, b = main(), main(launch_seed=S[:31] + bytes([S[31] ^ 1]))
    assert a.PARAMS_HASH != b.PARAMS_HASH and a.CHAIN_ID != b.CHAIN_ID
    assert a.PARAMS_HASH in a.genesis_header
    # all zero is none: not hashed, so no other network's hash changes
    t = P.params_for_test()
    assert t.replace(LAUNCH_SEED=bytes(32)).PARAMS_HASH == t.PARAMS_HASH != t.replace(LAUNCH_SEED=S).PARAMS_HASH


def test_networks_without_a_launch_seed_refuse_one():
    for net in ("goosecoin-3", "goosecoin-3-rehearsal", "goosecoin-3-xmrig", "goosecoin-main-rehearsal"):
        assert P.get_params(net).LAUNCH_SEED == bytes(32)
        with pytest.raises(ParamError, match="no LAUNCH_SEED"):
            P.get_params(net, launch_seed=S)
