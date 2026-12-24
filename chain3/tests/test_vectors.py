"""The test vectors of spec/vectors: the runner passes on the committed folder, the manifest is right, and (slow) the
generator makes the same bytes again, also under another PYTHONHASHSEED."""
import hashlib
import json
import os
import re
import subprocess
import sys

import pytest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.normpath(os.path.join(HERE, "..", ".."))
FOLDER = os.environ.get("VEC_DIR") or os.path.join(ROOT, "spec", "vectors")
GEN = os.path.join(ROOT, "chain3", "vecgen", "gen.py")
RUN = os.path.join(ROOT, "chain3", "vecgen", "run.py")


def vectors():
    for dp, _, fs in sorted(os.walk(FOLDER)):
        for f in sorted(fs):
            rel = os.path.relpath(os.path.join(dp, f), FOLDER)
            if rel.split(os.sep)[0] in ("prim", "cases"):
                with open(os.path.join(dp, f)) as fh:
                    for line in fh:
                        yield rel, json.loads(line)


def test_the_runner_passes_on_the_committed_folder():
    r = subprocess.run([sys.executable, RUN, FOLDER], capture_output=True, text=True)
    assert r.returncode == 0, r.stdout[-2000:]
    summary = json.loads(r.stdout.strip().splitlines()[-1])["summary"]
    assert summary["failed"] == "0" and int(summary["passed"]) >= 3000


def test_the_manifest_matches_the_files():
    m = json.load(open(os.path.join(FOLDER, "MANIFEST.json")))
    total = 0
    for path, e in m["files"].items():
        data = open(os.path.join(FOLDER, path), "rb").read()
        assert hashlib.sha256(data).hexdigest() == e["sha256"], path
        if path.endswith(".jsonl") and path.split("/")[0] in ("prim", "cases"):
            assert len(data.splitlines()) == int(e["vectors"]), path
        total += int(e["vectors"])
    assert total == int(m["total"]) >= 3000
    on_disk = {os.path.relpath(os.path.join(dp, f), FOLDER) for dp, _, fs in os.walk(FOLDER) for f in fs}
    assert on_disk - {"README.md", "MANIFEST.json"} == set(m["files"])


def test_every_reason_code_has_ten_blocks_and_every_op_one_vector():
    from goose3.errors import REASON_CODES
    counts, ops, ids = {}, set(), set()
    for rel, v in vectors():
        assert v["id"] not in ids
        ids.add(v["id"])
        ops.add(v["op"])
        if v["op"] == "block" and v["out"]["verdict"] == "reject":
            counts[v["out"]["code"]] = counts.get(v["out"]["code"], 0) + 1
    for c in REASON_CODES:
        assert counts.get(c, 0) >= 10, c
    want = {"hash", "address", "addr_class", "wallet_keys", "mldsa_sign", "mldsa_verify",
            "header", "tx", "snapshot", "body", "request", "keep", "next_target", "pow", "work", "net", "net_bad", "state_file",
            "leaf", "block", "hex", "user_hash", "net_same_id", "offer_tx", "offer_snapshot"}
    assert want <= ops, want - ops
    m = json.load(open(os.path.join(FOLDER, "MANIFEST.json")))
    assert {k: int(v) for k, v in m["reason_codes"].items()} == counts


def test_an_id_that_names_a_code_names_the_code_the_vector_ends_in():
    from goose3.errors import REASON_CODES
    names = set(REASON_CODES) | {"accept", "unknown_parent", "pending_parent"}
    for rel, v in vectors():
        if v["op"] not in ("block", "offer_tx", "offer_snapshot"):
            continue
        out = v["out"]
        real = out["code"] if out["verdict"] == "reject" else out["verdict"]
        for part in v["id"].split("/"):
            if part in names | {"not_an_entry"}:
                assert part == real, (v["id"], real)


def test_there_are_six_economy_chains_with_their_counts():
    chains = os.path.join(FOLDER, "chains")
    eco = []
    for f in sorted(os.listdir(chains)):
        if f.startswith("eco-"):
            head = json.loads(open(os.path.join(chains, f)).readline())
            eco.append(head)
    assert len(eco) >= 6
    for head in eco:
        assert 400 <= int(head["blocks"]) <= 1500, head["chain"]
        assert int(head["covers"]["payout_days"]) >= 5 and int(head["covers"]["snapshot_raise"]) >= 1


@pytest.mark.slow
def test_the_generator_reproduces_the_folder_byte_for_byte(tmp_path):
    for seed in ("0", "12345"):
        out = tmp_path / ("out" + seed)
        env = dict(os.environ, PYTHONHASHSEED=seed)
        subprocess.run([sys.executable, GEN, "--out", str(out)], check=True, env=env, capture_output=True)
        r = subprocess.run(["diff", "-r", "-x", "README.md", str(out), FOLDER], capture_output=True, text=True)
        assert r.returncode == 0, r.stdout[:2000]


def test_a_refused_state_file_of_item_4_breaks_exactly_one_thing():
    """05 §6 item 4 is the invariants of 03 §5: a file that is refused for one of them breaks that one only, so that a reader
    who stops at the first fault and one who counts all of them agree on the reason."""
    sys.path.insert(0, os.path.join(ROOT, "chain3"))
    from goose3 import invariants, statefile
    from goose3.errors import StateFileError
    from vecgen import ops
    objs = {}
    for f in os.listdir(os.path.join(FOLDER, "nets")):
        o = json.load(open(os.path.join(FOLDER, "nets", f)))
        objs[o["name"]] = o
    ctx = ops.Ctx(objs)
    failed, real = [], invariants._need

    def counting(cond, msg):
        if not cond:
            failed.append(msg)
    n = 0
    try:
        invariants._need = counting
        for rel, v in vectors():
            if v["op"] != "state_file" or v["out"]["ok"] or v.get("info", {}).get("item") != "4":
                continue
            del failed[:]
            try:
                statefile.read_state(ctx.params(v["in"]["net"]), bytes.fromhex(v["in"]["bytes"]))
            except StateFileError:
                pass
            except Exception:     # a check that needs what an earlier one has refused (a user without a booking has no last booking)
                pass
            n += 1
            # the same check failing for two accounts is one fault, and so are the two checks of item 16 about one account;
            # invariant 4 has several clauses, which are told apart
            kinds = {re.sub(r"[\d,]+", "#", m) if m.startswith("invariant 4:") else m.split(":")[0] for m in failed}
            assert len(kinds) <= 1, (v["id"], sorted(kinds))
    finally:
        invariants._need = real
    assert n >= 40


def test_the_state_file_vectors_of_item_4_name_the_item_in_info_and_not_in_out():
    for rel, v in vectors():
        if v["op"] == "state_file":
            assert "item" not in v["out"] and set(v["out"]) <= {"ok", "height", "root", "ext_root", "leaves"}, v["id"]
            assert ("info" in v) == (not v["out"]["ok"]), v["id"]


def test_a_block_refused_for_its_state_root_says_which_root_it_should_have_had():
    seen = 0
    for rel, v in vectors():
        if v["op"] == "block" and v["out"]["verdict"] == "reject":
            assert ("expected_root" in v["out"]) == (v["out"]["code"] == "E_STATE_ROOT"), v["id"]
            seen += v["out"]["code"] == "E_STATE_ROOT"
    assert seen >= 10


def test_the_json_views_use_the_names_of_the_rulebook():
    for rel, v in vectors():
        if v["op"] == "tx" and v["out"].get("type") == "send":
            assert "from" in v["out"] and "sender" not in v["out"], v["id"]
        if v["op"] == "snapshot" and v["out"]["ok"]:
            assert all(set(c) == {"user_id", "addr", "how"} for c in v["out"]["confirms"]), v["id"]
            assert all(set(e) == {"user_id", "milli", "team"} for e in v["out"]["entries"]), v["id"]
        if v["op"] == "user_hash":
            assert "user_id" in v["in"]["user"] and "uid" not in v["in"]["user"], v["id"]


def test_an_id_with_accept_ends_in_an_accepted_block():
    for rel, v in vectors():
        if v["op"] == "block" and "accept" in v["id"].split("/"):
            assert v["out"]["verdict"] == "accept", v["id"]


def test_every_refused_net_bad_constraint_has_an_accepted_twin_at_the_edge():
    ids = {v["id"]: v for rel, v in vectors() if v["op"] == "net_bad"}
    refused = [i for i, v in ids.items() if not v["out"]["ok"] and not i.endswith("-twin")]
    lone = [i for i in refused if i + "-twin" not in ids]
    # the files that are not a constraint of 06 §1 on one number have no twin of their own: a first state refused for its bytes, and
    # the first states of the rehearsal network and what goosecoin-main refuses, which have an accepted control
    assert all(i.startswith(("net_bad/rehearsal-first-state-", "net_bad/first-state-bad-bytes", "net_bad/goosecoin-main-"))
               for i in lone), lone
    assert ids["net_bad/rehearsal-control-ok"]["out"]["ok"] and ids["net_bad/goosecoin-main-control-ok"]["out"]["ok"]
    for i in refused:
        if i + "-twin" in ids:
            assert ids[i + "-twin"]["out"]["ok"], i


def test_every_code_a_single_entry_can_end_in_has_three_offers():
    codes = ("E_TX_AMOUNT", "E_TX_FEE", "E_TX_ADDR", "E_TX_KEY", "E_TX_NONCE", "E_TX_FUNDS", "E_TX_SIG", "E_ADMIN_NONCE", "E_ADMIN_SIG",
             "E_SNAP_ADDR", "E_SNAP_TIME", "E_SNAP_SIGNERS", "E_SNAP_CONFIRM", "E_SNAP_USER",
             "E_SNAP_SIG")
    count, kinds = {}, set()
    for rel, v in vectors():
        if v["op"] in ("offer_tx", "offer_snapshot"):
            assert rel == "cases/offer.jsonl"
            kinds.add(v["out"]["verdict"])
            if v["out"]["verdict"] == "reject":
                count[v["out"]["code"]] = count.get(v["out"]["code"], 0) + 1
    assert kinds == {"accept", "reject", "not_an_entry"}
    for c in codes:
        assert count.get(c, 0) >= 3, c
