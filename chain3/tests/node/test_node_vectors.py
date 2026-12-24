"""The vectors of spec/vectors, driven through the Core and not through the library (brief: "The vectors, through the core")."""
import json
import os
import time

import pytest

import vector_runner as vr

HERE = os.path.dirname(os.path.abspath(__file__))
FOLDER = os.environ.get("VEC_DIR") or os.path.normpath(os.path.join(HERE, "..", "..", "..", "spec", "vectors"))


@pytest.fixture(scope="module")
def runner(tmp_path_factory):
    r = vr.Runner(FOLDER, str(tmp_path_factory.mktemp("vec")))
    yield r
    r.close()


def test_vectors_through_the_core_every_chain_file_ends_at_its_last_block_with_its_root(runner):
    bad = []
    for name in sorted(runner.chains):
        head, blocks, end = runner.chains[name]
        if head["net"] == "rehearsal":
            continue
        res = runner.run_chain(name)
        if isinstance(res, dict):
            bad.append((name, res))
        elif res[0] != end:
            bad.append((name, res))
    assert not bad, bad[:3]
    print(f"\nchains through the core: {runner.counts['chains']}")


def test_vectors_through_the_core_every_block_case(runner):
    t = time.time()
    failed, n = [], 0
    for vid, ok, got in vr.run_cases(runner):
        n += 1
        if not ok:
            failed.append((vid, got))
    print(f"\nblock cases through the core: {n}, failed {len(failed)}, {int(time.time() - t)} s; {json.dumps(runner.counts)}")
    print("not driven (the first block cannot be pending):", runner.cannot)
    assert not failed, failed[:5]
    assert n >= 2000 and len(runner.cannot) == 4


def test_vectors_through_the_core_every_offer_tx_and_offer_snapshot_case(runner):
    t = time.time()
    failed, n, ops = [], 0, {}
    for vid, ok, got in vr.run_offer_cases(runner):
        n += 1
        ops[vid.split("/")[0]] = ops.get(vid.split("/")[0], 0) + 1
        if not ok:
            failed.append((vid, got))
    print(f"\noffer cases through the core: {n} {json.dumps(ops)}, failed {len(failed)}, {int(time.time() - t)} s")
    assert not failed, failed[:8]
    assert n == 162
