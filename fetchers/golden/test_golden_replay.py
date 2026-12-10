"""Golden replay (issue 67): fetchers A, B and C, on the recorded Kessler files and the test chain, sign the
snapshot bytes recorded in fetchers/golden/expected, byte for byte. A refactor of a fetcher must keep this green
and must not edit anything under fetchers/golden/inputs or fetchers/golden/expected.

    python3 -m pytest fetchers/golden -q        # about one real minute: the three fetchers run side by side
"""
import json
from concurrent.futures import ThreadPoolExecutor

import pytest

from fetchers.golden import replay as R
from goose3 import get_params

PARAMS = get_params("goosecoin-3-test", genesis_time=R.GENESIS, **R.OVERRIDES)


def expected(impl):
    return json.load(open(R.expected_path(impl)))


def problems(raw, gold):
    """Everything in which snapshot bytes `raw` differ from the golden ones (empty = byte for byte the same)."""
    core, signers, by_pos = R.split_snapshot(raw)
    out = []
    if core != bytes.fromhex(gold["core"]):
        out.append("core differs")
    if len(by_pos) < 2:
        out.append("fewer than two signatures")
    for pos, sig in by_pos.items():
        if sig != bytes.fromhex(gold["signatures"][str(pos)]):
            out.append("signature %d differs" % pos)
    want = bytes.fromhex(gold["core"]) + bytes([signers]) + b"".join(
        bytes.fromhex(gold["signatures"][str(p)]) for p in sorted(by_pos))
    if raw != want:
        out.append("bytes differ")
    return out


@pytest.fixture(scope="module")
def runs():
    """Each fetcher's replay, run side by side (own ports and folders)."""
    with ThreadPoolExecutor(3) as ex:
        results = dict(zip(R.IMPLS, ex.map(R.run, R.IMPLS)))
    yield results
    for r in results.values():
        R.cleanup(r)


@pytest.mark.parametrize("impl", R.IMPLS)
def test_signed_snapshot_is_byte_for_byte_the_golden_one(runs, impl):
    snaps = runs[impl]["snapshots"]
    assert snaps, "the fetchers handed no snapshot to the chain"
    gold = expected(impl)
    for raw in snaps:
        assert problems(raw, gold) == []


@pytest.mark.parametrize("impl", R.IMPLS)
def test_the_chain_took_the_golden_snapshot(runs, impl):
    inc = runs[impl]["included"]
    assert len(inc) == 1
    core = bytes.fromhex(expected(impl)["core"])
    import hashlib
    assert inc[0]["core_hash"] == hashlib.sha3_256(core).hexdigest()
    assert inc[0]["export_time"] == R.EXPORT and inc[0]["base_height"] == 0


def test_the_three_fetchers_sign_the_same_core():
    cores = {i: expected(i)["core"] for i in R.IMPLS}
    assert len(set(cores.values())) == 1, cores
    assert len({json.dumps(expected(i)["signatures"], sort_keys=True) for i in R.IMPLS}) == 1


def test_golden_signatures_are_the_oracles_own():
    gold = expected("a")
    core = bytes.fromhex(gold["core"])
    want = R.oracle_signatures(PARAMS, core)
    assert {int(p): bytes.fromhex(s) for p, s in gold["signatures"].items()} == want


def test_golden_core_has_the_expected_meaning():
    """What the golden snapshot says, in words: four confirms and four entries, no confirm for the user whose
    name shows no code or the one who sent no request."""
    core = bytes.fromhex(expected("a")["core"])
    sn = R._frame_snapshot(R._Reader(core + b"\x00"))
    assert sn.export_time == R.EXPORT and sn.base_height == 0
    assert [c[0] for c in sn.confirms] == R.TEST_USERS[:4]
    assert [e[0] for e in sn.entries] == R.TEST_USERS[:4]
    assert [e[2] for e in sn.entries] == R.TEST_TEAMS[:4]


def test_the_check_notices_one_changed_byte(runs):
    raw = runs["a"]["snapshots"][0]
    gold = expected("a")
    assert problems(raw, gold) == []
    core_len = len(R.split_snapshot(raw)[0])
    for at in (10, 40, core_len - 1, core_len + 1, core_len + 100):
        bad = bytearray(raw)
        bad[at] ^= 1
        try:
            found = problems(bytes(bad), gold)
        except Exception:
            found = ["does not decode"]
        assert found, "a change at byte %d was not noticed" % at


def test_recorded_kessler_files_are_what_the_stand_in_serves():
    from kessler import tables_xml
    assert open(R.inputs_path("kessler-tables.xml"), encoding="utf-8").read() == tables_xml(R.EXPORT)
    users = open(R.inputs_path("kessler-users.xml"), encoding="utf-8").read()
    assert users.count("<user>") == 548 + 6
