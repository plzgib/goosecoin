#!/usr/bin/env python3
"""Live 3-oracle (Fetchers A, B, and C) protocol hardening and real-goosenode bridge drill.

Verifies on real OS processes:
  1a. sc_basic on impls=('a', 'b', 'c') — 3 full live exports, 40->50 accounts, 0 disagreements.
  1b. Live < 5 min keep-vs-move cancel race across ('a', 'b', 'c'), verifying signer copy
      acquisition before KEEP submission, checked KEEP result, and exact event-log virtual
      timing (0 < check_ev['vt'] - copy_ev['vt'] < copy_life=300s with no copy_dropped).
  1c. Live adversarial flood of 210 structurally valid, ML-DSA-44 signed Snapshot spam signatures
      (>= 59 bytes, delivered HTTP 200 across all 3 fetchers A/B/C) plus wrong-sender proposals
      whose snapshot core is validly ML-DSA-44 signed by the actual third-party turn owner
      (isolating the sender-ownership check from signature/self-turn rejection), confirming
      honest E1 quorum succeeds across non-empty event logs and no spam/wrong-sender core is
      ever accepted or signed. (Exact in-memory sig-map eviction <= 64 across A, B, and C is
      asserted directly in fetchers/tests/test_protocol_hardening.py.)
  1d. Real compiled Rust goosenode (mined to h >= 20) + fetchers/deploy/rustnode.py proving
      single-call /p2p/blocks batching (20 blocks returned > 16-block /api/block fallback cap)
      + live Fetchers A, B, and C syncing, accepting the export file, taking a real wallet
      science-link request, and assembling a real 2-of-3 ML-DSA-44 snapshot mined into a
      real Rust goosenode block.

Usage:
  python3 fetchers/testnet/drill_protocol_and_rustnode_live.py [work_dir] [goosenode_bin]
  (or set DRILLS=1a,1b,1c,1d and/or GOOSENODE=/path/to/goosenode)
"""
import gzip
import hashlib
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
for p in (ROOT, os.path.join(ROOT, "chain3"), os.path.join(ROOT, "fetchers", "testnet")):
    if p not in sys.path:
        sys.path.insert(0, p)

import harness
import scenarios
from goose3 import crypto, get_params
from goose3.block import decode_block
from goose3.chain import Wallet
from goose3.codec import Snapshot
from goose3.params import ORACLE_SECRETS

ALL_DRILLS = ("1a", "1b", "1c", "1d")


_ORIG_NET_CLOSE = harness.Net.close


def close_net(net):
    if net is None or getattr(net, "_closed", False):
        return
    net._closed = True
    procs = list(getattr(net, "procs", {}).values())
    try:
        if getattr(net, "relay", None) is not None:
            _ORIG_NET_CLOSE(net)
        else:
            for p in procs:
                try:
                    os.killpg(p.pid, signal.SIGKILL)
                except Exception:
                    try:
                        p.kill()
                    except Exception:
                        pass
    finally:
        wait_errs = []
        for p in procs:
            try:
                p.wait(timeout=5)
            except Exception as e:
                wait_errs.append((getattr(p, "pid", None), repr(e)))
        if wait_errs:
            raise RuntimeError(f"child process(es) failed to exit cleanly: {wait_errs}")


class _SafeNet(harness.Net):
    """Ensure any child processes started before a constructor failure are killed and reaped."""

    def __init__(self, *args, **kwargs):
        self.procs = {}
        self.relay = None
        try:
            super().__init__(*args, **kwargs)
        except BaseException as exc:
            try:
                close_net(self)
            except Exception as cleanup_err:
                raise RuntimeError(
                    f"Net startup failed ({exc!r}) and partial-startup cleanup failed: {cleanup_err}"
                ) from exc
            raise


def free_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def http_json(method, url, obj=None, timeout=15):
    data = None if obj is None else json.dumps(obj).encode()
    hdrs = {"Content-Type": "application/json"} if data is not None else {}
    req = urllib.request.Request(url, data=data, method=method, headers=hdrs)
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read() or b"{}")


def write_private_conf(directory, obj):
    os.makedirs(directory, mode=0o700, exist_ok=True)
    path = os.path.join(directory, "conf.json")
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        json.dump(obj, f)
    return path


def run_scenario(label, fn):
    print(f"=== [Drill/{label}] Starting cross-impl ('a','b','c') ===", flush=True)
    t0 = time.time()
    res = scenarios.Result(label)
    fn(("a", "b", "c"), res)
    dt = round(time.time() - t0, 1)
    for c in res.checks:
        status = "PASS" if c["ok"] else "FAIL"
        print(f"  [{status}] {c['what']} :: {c['detail']}", flush=True)
    assert res.ok, f"Drill/{label} failed: {res.checks}"
    print(f"=== [Drill/{label}] PASS ({dt}s) ===", flush=True)


def drill_1b_q3b2_live_keep_under_5min(run_root):
    print("=== [Drill/1b-q3b2-live] Live <5m keep-vs-move cancel race across A/B/C ===", flush=True)
    t0 = time.time()
    D, HP, S = 0, 1, 2
    net = None
    try:
        net = _SafeNet(
            "q3b2-clean-abc",
            impls=("a", "b", "c"),
            scale=60.0,
            base_port=17600,
            overrides={"REBIND_BLOCKS": 60},
            start=[HP, S],
            knobs_per={S: {"copy_life": 300}},
            run_root=run_root,
        )
        _d_pk, d_sk = crypto.wallet_keys(ORACLE_SECRETS[D])
        net.wait_height(70)
        owner, thief = Wallet.from_int(91001), Wallet.from_int(91002)
        V = harness.Account(300001, 91001, credit="5000.000000")
        filler = [harness.Account(300100 + k, 92000 + k, credit="%d.0" % (700 + k)) for k in range(5)]
        base = harness.base_users()
        rows = lambda: base + [V.row()] + [f.row() for f in filler]

        T1 = scenarios.publish_now(net, rows())
        tip = net.tip()
        wp = harness.WalletPost(net)
        wp.add("own", harness.request(net.p, V.uid, owner, tip), "request")
        for f in filler:
            wp.add(f.uid, harness.request(net.p, f.uid, f.w, tip), "request", sender="198.51.100.77")
        r1 = scenarios.wait_included(net, T1)
        assert [V.uid, owner.addr.hex(), 0] in r1["confirms"]

        V.name_code_addr = thief.addr
        T2 = T1 + 3600
        net.wait_until(lambda: net.now() >= T2 + 2280, 7200, 30, "E2 time")
        net.publish(T2, users=rows())
        wp.add("thief", harness.request(net.p, V.uid, thief, net.tip()), "request", sender="203.0.113.66", only=[HP, S])
        r2 = scenarios.wait_included(net, T2)
        assert [V.uid, thief.addr.hex(), 0] in r2["confirms"]

        captured = []

        def hook(i, j, path, obj):
            if {i, j} == {HP, S}:
                if i == HP and path == "/oracle/proposal":
                    captured.append((net.now(), obj))
                return []
            return None

        net.relay.hook = hook
        net.stop_fetcher(S)

        T3 = T2 + 3600
        net.wait_until(lambda: net.now() >= T3 + 2280, 7200, 30, "E3 time")
        net.publish(T3, users=rows())
        ready_at = T3 + 2280 + 1200
        net.wait_until(lambda: net.now() >= ready_at + 30, 7200, 10, "E3 ready")

        def completion():
            for _vt, obj in reversed(captured):
                sn = harness.decode_core(obj["core"])
                if any(c[0] == V.uid and c[1] == thief.addr and c[2] == 0 for c in sn.confirms):
                    return obj

        comp = net.wait_until(completion, 4 * 3600, 10, "HP completing proposal")
        net.start_fetcher(S)
        t_d = next(t for t in range(3) if scenarios._turn_of(T3, t, 3) == D)
        tipn = net.tip()
        base_h = (tipn - 12) // 120 * 120
        bid = harness.http("GET", net.node_url + "/block/%d" % base_h)["id"] if base_h > 0 else ("00" * 32)
        raw = gzip.decompress(urllib.request.urlopen(net.kess_url + "/stats/user.gz").read())
        file_hash = hashlib.sha3_256(raw).digest()
        bogus = Snapshot(T3, base_h, [], [(V.uid, 1, 79)], file_hash=file_hash)
        sig_prime = crypto.sign(d_sk, net.p.CHAIN_ID + bogus.core, net.p.CTX_SNAP)
        prime_msg = {
            "export_time": T3,
            "t": t_d,
            "core": bogus.core.hex(),
            "sig": sig_prime.hex(),
            "b_hash": bid,
            "records": [],
        }
        harness.http(
            "POST",
            net.fetch_urls[S] + "/oracle/proposal",
            prime_msg,
            net.relay.headers_for(D, S, "/oracle/proposal", prime_msg, None),
        )

        # Confirm S actually recorded its signer copy for (T3, t_d, proposer=D) before victim submits KEEP.
        def find_signer_copy():
            for e in net.events(S):
                if (
                    e.get("ev") == "copy"
                    and e.get("role") == "signer"
                    and e.get("export_time") == T3
                    and e.get("t") == t_d
                    and e.get("proposer") == D
                ):
                    return e
            return None

        copy_ev = net.wait_until(find_signer_copy, 120, 5, "S takes signer copy for D's turn")

        # Submit victim's KEEP at S's synced tip (allowing set_aside if tip moves slightly) and verify acceptance.
        s_tip = int(net.status(S).get("tip", 0))
        keep_made = min(net.tip(), s_tip) if s_tip > 0 else net.tip()
        keep_res = net.submit(harness.keep(net.p, V.uid, owner, keep_made), "keep", sender="192.0.2.10", only=[S])
        assert S in keep_res and keep_res[S].get("result") in ("taken", "known", "queued", "set_aside"), (
            f"KEEP submission to S failed: {keep_res}"
        )

        # Wait to >=120s after S took its copy while staying well inside copy_life=300s, then send completing proposal.
        net.wait_until(lambda: net.now() >= copy_ev["vt"] + 120, 7200, 5, "gap_v>=120")
        comp = completion()
        core = bytes.fromhex(comp["core"])
        sig_comp = crypto.sign(d_sk, net.p.CHAIN_ID + core, net.p.CTX_SNAP)
        comp_msg = {
            "export_time": T3,
            "t": t_d,
            "core": comp["core"],
            "sig": sig_comp.hex(),
            "b_hash": comp["b_hash"],
            "records": comp["records"],
        }
        harness.http(
            "POST",
            net.fetch_urls[S] + "/oracle/proposal",
            comp_msg,
            net.relay.headers_for(D, S, "/oracle/proposal", comp_msg, None),
        )

        def find_answer_event():
            for e in net.events(S):
                if (
                    e.get("ev") == "check"
                    and e.get("core_sha3") == harness.sha3(core)
                    and e.get("result") == "answer"
                    and V.uid in e.get("user_ids", [])
                ):
                    return e
            return None

        check_ev = net.wait_until(find_answer_event, 150, 5, "S checks completing core and answers with victim uid")
        evs = net.events(S)
        # Measure race duration strictly from Fetcher C's own virtual timestamps between copy and check.
        race_vt = float(check_ev["vt"]) - float(copy_ev["vt"])
        assert 0.0 < race_vt < 300.0, (
            f"completing proposal check must occur inside copy_life=300s: copy_vt={copy_ev['vt']} check_vt={check_ev['vt']} delta={race_vt:.1f}s"
        )
        dropped_before_check = [
            e for e in evs
            if e.get("ev") == "copy_dropped"
            and e.get("export_time") == T3
            and e.get("t") == t_d
            and float(e.get("vt", 0)) <= float(check_ev["vt"])
        ]
        assert not dropped_before_check, f"original signer copy must remain active through check: {dropped_before_check}"
        signed = [e for e in evs if e.get("ev") == "signed" and e.get("core_sha3") == harness.sha3(core)]
        keep_added = [e for e in evs if e.get("ev") == "keep_added" and e.get("user_id") == V.uid]
        u_after = net.users()["users"][str(V.uid)]
        assert keep_added, f"S must log keep_added for victim uid {V.uid}: {evs[-15:]}"
        assert not signed, f"S must NOT sign thief core after keep arrived: {signed}"
        assert u_after["addr"] == owner.addr.hex(), f"thief must not steal victim account: {u_after}"
        dt = round(time.time() - t0, 1)
        print(f"=== [Drill/1b-q3b2-live] PASS ({dt}s, event_delta_v={race_vt:.1f}s < 300s): S answered [300001], refused to sign, owner preserved ===", flush=True)
    finally:
        close_net(net)


def drill_1c_live_spam_and_wrong_sender_flood(run_root):
    print("=== [Drill/1c-spam-flood] Live 210 valid signed Snapshot spam sigs + owner-signed wrong-sender proposals across A/B/C ===", flush=True)
    t0 = time.time()
    net = None
    try:
        net = _SafeNet(
            "proto-spam-abc",
            impls=("a", "b", "c"),
            scale=60.0,
            base_port=18300,
            overrides={"REBIND_BLOCKS": 240},
            knobs={"copy_life": 900},
            run_root=run_root,
        )
        net.wait_height(70)
        victim = harness.Account(320001, 7101, credit="500.0")
        other = harness.Account(320002, 7102, credit="200.0")
        base = harness.base_users()

        T1 = scenarios.publish_now(net, base + [victim.row(), other.row()])
        tip = net.tip()
        wp = harness.WalletPost(net)
        wp.add(victim.uid, harness.request(net.p, victim.uid, victim.w, tip), "request", sender="198.51.100.11")
        wp.add(other.uid, harness.request(net.p, other.uid, other.w, tip), "request", sender="198.51.100.12")

        # Pause mining while waiting for all 3 fetchers to become ready for T1 so E1 CANNOT land on-chain
        # before Fetcher C reaches ready_time and evaluates item 1 (eliminating both the 3*copy_life
        # expiration window and any A+B early-inclusion race).
        net.ctl("pause", {"paused": True})
        net.wait_until(
            lambda: all(net.status(i).get("newest_export") == T1 and net.status(i).get("ready") for i in (0, 1, 2)),
            3600,
            10,
            "all 3 fetchers ready for T1 while mining paused",
        )

        raw_xml = gzip.decompress(urllib.request.urlopen(net.kess_url + "/stats/user.gz").read())
        file_hash = hashlib.sha3_256(raw_xml).digest()
        base_h = max(0, (tip - 12) // 120 * 120)
        bid = harness.http("GET", net.node_url + "/block/%d" % base_h)["id"] if base_h > 0 else ("00" * 32)
        sks = {i: crypto.wallet_keys(ORACLE_SECRETS[i])[1] for i in (0, 1, 2)}

        # Deliver the 3 owner-signed wrong-sender proposals while all 3 fetchers are ready and mining is paused.
        # For each (dst, sender, owner) triple of 3 distinct oracles:
        #   - choose turn `bad_t` in 3..6 owned by `owner` (disjoint from honest turns 0..2, owner != dst & != sender),
        #   - sign `wrong_core` with `sks[owner]` (so snapshot signature check PASSES against keys[owner]),
        #   - transmit wire-signed by `sender` (so ONLY the sender-ownership guard `frm != owner` rejects it).
        wrong_sn = Snapshot(T1, base_h, [], [(329999, 999, 79)], file_hash=file_hash)
        wrong_core = wrong_sn.core
        wrong_hash = harness.sha3(wrong_core)
        wrong_targets = []
        for dst, sender, owner in ((0, 2, 1), (1, 2, 0), (2, 0, 1)):
            bad_t = next(t for t in range(3, 6) if scenarios._turn_of(T1, t, 3) == owner)
            assert owner != dst and owner != sender
            owner_sig = crypto.sign(sks[owner], net.p.CHAIN_ID + wrong_core, net.p.CTX_SNAP)
            bad_prop = {
                "export_time": T1,
                "t": bad_t,
                "base_height": base_h,
                "b_hash": bid,
                "core": wrong_core.hex(),
                "sig": owner_sig.hex(),
                "records": [],
            }
            harness.http(
                "POST",
                net.fetch_urls[dst] + "/oracle/proposal",
                bad_prop,
                net.relay.headers_for(sender, dst, "/oracle/proposal", bad_prop, None),
            )
            wrong_targets.append((dst, sender, owner, bad_t))

        # Positively confirm all 3 fetchers (A, B, C) dropped the wrong-sender proposal at item 1 BEFORE unpausing.
        def all_dropped_wrong_sender():
            for dst, _sender, _owner, _bad_t in wrong_targets:
                if not any(
                    e.get("ev") == "check"
                    and e.get("core_sha3") == wrong_hash
                    and e.get("result") == "drop"
                    and e.get("item") == 1
                    for e in net.events(dst)
                ):
                    return False
            return True

        net.wait_until(all_dropped_wrong_sender, 600, 5, "all 3 fetchers log item-1 drop for wrong-sender proposal")

        # Now deliver 70 structurally valid, ML-DSA-44 signed Snapshot spam cores (>=59 bytes) to all 3 live fetchers:
        #   oracle 2 -> dst in (0, 1) (Fetchers A & B), oracle 0 -> dst = 2 (Fetcher C).
        spam_hashes = set()
        delivered_sigs = 0
        for k in range(70):
            sn = Snapshot(T1, base_h, [], [(320100 + k, 100 + k, 79)], file_hash=file_hash)
            core_bytes = sn.core
            assert len(core_bytes) >= 59, f"spam core must be structurally valid (>=59B), got {len(core_bytes)}"
            assert harness.decode_core(core_bytes.hex()).export_time == T1
            spam_hashes.add(harness.sha3(core_bytes))
            sig2 = crypto.sign(sks[2], net.p.CHAIN_ID + core_bytes, net.p.CTX_SNAP)
            msg2 = {"core": core_bytes.hex(), "position": 2, "sig": sig2.hex()}
            for dst in (0, 1):
                harness.http(
                    "POST",
                    net.fetch_urls[dst] + "/oracle/signature",
                    msg2,
                    net.relay.headers_for(2, dst, "/oracle/signature", msg2, None),
                )
                delivered_sigs += 1
            sig0 = crypto.sign(sks[0], net.p.CHAIN_ID + core_bytes, net.p.CTX_SNAP)
            msg0 = {"core": core_bytes.hex(), "position": 0, "sig": sig0.hex()}
            harness.http(
                "POST",
                net.fetch_urls[2] + "/oracle/signature",
                msg0,
                net.relay.headers_for(0, 2, "/oracle/signature", msg0, None),
            )
            delivered_sigs += 1
        assert delivered_sigs == 210, f"expected 210 delivered spam signatures across A/B/C, got {delivered_sigs}"

        # Unpause mining and verify honest E1 quorum still lands cleanly on-chain.
        net.ctl("pause", {"paused": False})
        r1 = scenarios.wait_included(net, T1)
        linked_uids = {c[0] for c in r1["confirms"]}
        assert victim.uid in linked_uids and other.uid in linked_uids, f"E1 failed under valid spam flood: {r1}"
        # Positively verify all 3 fetchers (A, B, C) explicitly dropped the owner-signed wrong-sender
        # proposal at item 1 (proving `frm != owner` fired), produced non-empty honest E1 events, and
        # never created a signer copy or signed any spam or wrong-sender core.
        honest_signers = 0
        for dst, sender, owner, bad_t in wrong_targets:
            evs = net.events(dst)
            assert evs, f"fetcher {dst} event log unexpectedly empty"
            if any(e.get("ev") in ("propose", "signed", "finished") and e.get("export_time") == T1 for e in evs):
                honest_signers += 1
            dropped_item1 = [
                e for e in evs
                if e.get("ev") == "check"
                and e.get("core_sha3") == wrong_hash
                and e.get("result") == "drop"
                and e.get("item") == 1
            ]
            assert dropped_item1, (
                f"fetcher {dst} must positively log item-1 drop for owner-signed wrong-sender proposal: {evs[-20:]}"
            )
            bad_signed = [
                e for e in evs
                if e.get("ev") == "signed" and e.get("core_sha3") in (spam_hashes | {wrong_hash})
            ]
            bad_copy = [
                e for e in evs
                if e.get("ev") == "copy"
                and e.get("role") == "signer"
                and e.get("export_time") == T1
                and e.get("t") == bad_t
            ]
            assert not bad_signed, f"fetcher {dst} signed a spam/wrong-sender core: {bad_signed}"
            assert not bad_copy, f"fetcher {dst} accepted spoofed wrong-sender proposal copy (t={bad_t}): {bad_copy}"
        assert honest_signers >= 2, f"expected >=2 fetchers with honest E1 protocol events, got {honest_signers}"
        dt = round(time.time() - t0, 1)
        print(f"=== [Drill/1c-spam-flood] PASS ({dt}s): 210 valid signed spam sigs + 3 owner-signed wrong-sender proposals rejected across A/B/C; E1 linked at h={r1['height']} ===", flush=True)
    finally:
        close_net(net)


def drill_1d_real_rust_goosenode_and_bridge(work, goosenode_bin):
    print("=== [Drill/1d-rustnode] Real compiled Rust goosenode + rustnode.py /p2p/blocks batching + live Fetchers A/B/C ===", flush=True)
    t0 = time.time()
    dwork = os.path.join(work, "rustnode-drill")
    shutil.rmtree(dwork, ignore_errors=True)
    os.makedirs(dwork, exist_ok=True)

    p_node = free_port()
    p_bridge = free_port()
    p_kess = free_port()
    p_fetch = [free_port(), free_port(), free_port()]
    genesis = int(time.time()) - 1800
    miner_addr = Wallet.from_int(9001).addr.hex()
    start_target = "904625697166532776746648320380374280103671755200316906558262375061821325311"
    pow_limit = "7237005577332262213973186563042994240829374041602535252466099000494570602495"

    procs = []
    log_files = []
    try:
        node_out = open(os.path.join(dwork, "goosenode.log"), "w", encoding="utf-8")
        log_files.append(node_out)
        p_gn = subprocess.Popen(
            [
                goosenode_bin,
                "--net", "goosecoin-3-test",
                "--data", os.path.join(dwork, "node-data"),
                "--listen", f"127.0.0.1:{p_node}",
                "--public", "--alone", "--allow-private-peers",
                "--genesis-time", str(genesis),
                "--mine", miner_addr,
                "--threads", "1",
                "--test-param", f"START_TARGET={start_target}",
                "--test-param", f"POW_LIMIT={pow_limit}",
            ],
            stdout=node_out,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        procs.append(p_gn)

        # Mine at least 20 blocks so a single /blocks?from=1&max=20 call proves /p2p/blocks batching
        # (exceeding rustnode.py's 16-block /api/block fallback cap).
        node_url = f"http://127.0.0.1:{p_node}"
        deadline = time.time() + 60
        tip_h = 0
        while time.time() < deadline:
            try:
                st = http_json("GET", node_url + "/api/status", timeout=2)
                tip_h = int(st["height"])
                if tip_h >= 20:
                    break
            except Exception:
                pass
            time.sleep(0.25)
        assert tip_h >= 20, f"real goosenode did not reach height 20 (got {tip_h}):\n" + open(os.path.join(dwork, "goosenode.log")).read()[-1000:]
        print(f"  [PASS] Real compiled Rust goosenode live & mined to height={tip_h}", flush=True)

        bridge_out = open(os.path.join(dwork, "rustnode.log"), "w", encoding="utf-8")
        log_files.append(bridge_out)
        p_br = subprocess.Popen(
            [sys.executable, os.path.join(ROOT, "fetchers", "deploy", "rustnode.py"), str(p_bridge), node_url],
            cwd=ROOT,
            stdout=bridge_out,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        procs.append(p_br)
        bridge_url = f"http://127.0.0.1:{p_bridge}"
        deadline = time.time() + 15
        br_tip = None
        while time.time() < deadline:
            try:
                br_tip = http_json("GET", bridge_url + "/tip", timeout=2)
                if br_tip["height"] >= 20:
                    break
            except Exception:
                pass
            time.sleep(0.2)
        assert br_tip and br_tip["height"] >= 20, f"rustnode.py did not sync /tip: {br_tip}"
        blks = http_json("GET", bridge_url + "/blocks?from=1&max=20", timeout=5)
        assert len(blks["blocks"]) == 20, (
            f"expected 20 blocks from /p2p/blocks batching (>16 fallback cap), got {len(blks['blocks'])}"
        )
        print(f"  [PASS] rustnode.py bridged /tip (h={br_tip['height']}) and /blocks (20 blocks via /p2p/blocks batching)", flush=True)

        # Start kessler stand-in first, then start & sync all 3 fetchers to goosenode BEFORE publishing the export.
        kess_conf = os.path.join(dwork, "kessler.json")
        with open(kess_conf, "w", encoding="utf-8") as f:
            json.dump({"listen": f"127.0.0.1:{p_kess}"}, f)
        kess_out = open(os.path.join(dwork, "kessler.log"), "w", encoding="utf-8")
        log_files.append(kess_out)
        p_ks = subprocess.Popen(
            [sys.executable, os.path.join(ROOT, "fetchers", "testnet", "kessler.py"), kess_conf],
            cwd=os.path.join(ROOT, "fetchers", "testnet"),
            stdout=kess_out,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        procs.append(p_ks)
        kess_url = f"http://127.0.0.1:{p_kess}"
        time.sleep(0.5)

        ordered = sorted((crypto.wallet_keys(s)[0], s) for s in ORACLE_SECRETS)
        impls = ("a", "b", "c")
        knobs = dict(
            harness.DEFAULT_KNOBS,
            base_step=6,
            base_depth=6,
            ready_delay=20,
            fetch_every=1,
            turn_length=30,
        )
        boot_s = int(time.time())
        env_py = dict(os.environ, PYTHONUNBUFFERED="1", PYTHONPATH=os.pathsep.join([ROOT, os.path.join(ROOT, "chain3")]))
        for i, impl in enumerate(impls):
            fdir = os.path.join(dwork, f"f{i}_{impl}")
            os.makedirs(fdir, exist_ok=True)
            peers = {str(j): f"http://127.0.0.1:{p_fetch[j]}" for j in range(3) if j != i}
            fconf = {
                "net": "goosecoin-3-test",
                "genesis_time": genesis,
                "params_overrides": {"START_TARGET": int(start_target), "POW_LIMIT": int(pow_limit)},
                "position": i,
                "secret_hex": ordered[i][1].hex(),
                "listen": f"127.0.0.1:{p_fetch[i]}",
                "peers": peers,
                "node": bridge_url,
                "view": impl,
                "kessler": kess_url,
                "data_dir": fdir,
                "clock": {"v0": float(boot_s), "r0": float(boot_s), "scale": 1.0, "skew": 0.0},
                "knobs": knobs,
            }
            cpath = write_private_conf(fdir, fconf)
            fout = open(os.path.join(dwork, f"f{i}_{impl}.log"), "w", encoding="utf-8")
            log_files.append(fout)
            pf = subprocess.Popen(
                [sys.executable, "-m", f"fetchers.{impl}", cpath],
                cwd=ROOT,
                stdout=fout,
                stderr=subprocess.STDOUT,
                env=env_py,
                start_new_session=True,
            )
            procs.append(pf)

        # Wait until all 3 fetchers are live and synced to goosenode (tip >= 20) BEFORE publishing the export.
        synced_tips = []
        for i in range(3):
            dl = time.time() + 30
            last_st = None
            last_err = None
            while time.time() < dl:
                try:
                    st = http_json("GET", f"http://127.0.0.1:{p_fetch[i]}/status", timeout=2)
                    last_st = st
                    if st.get("tip", 0) >= 20:
                        synced_tips.append(int(st["tip"]))
                        break
                except Exception as e:
                    last_err = repr(e)
                time.sleep(0.25)
            else:
                raise RuntimeError(f"fetcher {i} ({impls[i]}) failed to sync: last_st={last_st} last_err={last_err}")
        print(f"  [PASS] Live Fetchers A, B, and C synced to real Rust goosenode via rustnode.py (tips={synced_tips})", flush=True)

        # Publish the Kessler export, wait for ALL 3 fetchers (A, B, C) to accept that exact export
        # BEFORE ready_delay=20s elapses, THEN submit the wallet science-link request and confirm retention
        # before proposal readiness begins.
        acct = harness.Account(440001, 8111, credit="333.25")
        now_s = int(time.time())
        export_t = now_s - 600
        http_json(
            "POST",
            kess_url + "/ctl/publish",
            {
                "update_time": export_t,
                "tables_lm": now_s,
                "user_lm": now_s,
                "users": harness.base_users() + [acct.row()],
            },
        )
        dl = time.time() + 12
        accepted_sts = None
        while time.time() < dl:
            sts = [http_json("GET", f"http://127.0.0.1:{p_fetch[i]}/status", timeout=2) for i in range(3)]
            if all(st.get("newest_export") == export_t for st in sts):
                accepted_sts = sts
                break
            time.sleep(0.2)
        assert accepted_sts is not None, f"Not all 3 fetchers accepted export_t={export_t} within 12s"
        assert all(not st.get("ready", False) for st in accepted_sts), (
            f"Export readiness elapsed before request submission: {accepted_sts}"
        )

        p_py = get_params("goosecoin-3-test", genesis_time=genesis, START_TARGET=int(start_target), POW_LIMIT=int(pow_limit))
        cur_tip = min(int(st["tip"]) for st in accepted_sts)
        req_rec = harness.request(p_py, acct.uid, acct.w, cur_tip)
        sub_res = http_json("POST", f"http://127.0.0.1:{p_fetch[0]}/submit", {"type": "request", "hex": req_rec.encode().hex()})
        assert sub_res.get("result") in ("taken", "known", "queued", "set_aside"), f"submit failed: {sub_res}"
        dl_hold = time.time() + 6
        held_ok = False
        while time.time() < dl_hold:
            st0 = http_json("GET", f"http://127.0.0.1:{p_fetch[0]}/status", timeout=2)
            held = st0.get("held") or {}
            if int(held.get("requests", 0)) >= 1:
                assert not st0.get("ready", False), f"Request held only after readiness began: {st0}"
                held_ok = True
                break
            time.sleep(0.2)
        assert held_ok, "Fetcher A did not retain submitted wallet request before proposal readiness"

        # Wait for A+B+C to reach 2-of-3 quorum, submit snapshot via rustnode.py -> goosenode /p2p/snapshot,
        # and mine the snapshot into a real Rust block.
        landed = False
        dl = time.time() + 65
        while time.time() < dl:
            try:
                st1 = http_json("GET", f"http://127.0.0.1:{p_fetch[1]}/status", timeout=2)
                if int(st1.get("last_export", 0)) >= export_t:
                    landed = True
                    break
            except Exception:
                pass
            time.sleep(0.3)

        bridge_log = open(os.path.join(dwork, "rustnode.log"), encoding="utf-8").read()
        assert "snapshot_to_node" in bridge_log and "accepted" in bridge_log, f"No accepted snapshot reached rustnode.py!\n{bridge_log}"
        assert landed, f"Snapshot accepted by goosenode but never observed on-chain!\n{bridge_log}"

        acc_json = http_json("GET", f"{node_url}/api/account?addr={acct.w.addr.hex()}", timeout=5)
        sci_info = acc_json.get("science") or {}
        assert str(sci_info.get("user_id")) == str(acct.uid), f"goosenode /api/account did not link uid {acct.uid}: {acc_json}"

        cur_h = int(http_json("GET", node_url + "/api/status")["height"])
        found_h = None
        for h in range(cur_h, max(0, cur_tip - 5), -1):
            blk = http_json("GET", f"{node_url}/api/block?height={h}")
            _, body = decode_block(p_py, bytes.fromhex(blk["block"]))
            if any(sn.export_time == export_t and any(c[0] == acct.uid and c[1] == acct.w.addr for c in sn.confirms)
                   for sn in body.snapshots):
                found_h = h
                break
        assert found_h is not None, f"Snapshot with confirm uid={acct.uid} not found in Rust blocks {cur_tip-5}..{cur_h}"
        dt = round(time.time() - t0, 1)
        print(f"=== [Drill/1d-rustnode] PASS ({dt}s): real 2-of-3 ML-DSA-44 snapshot mined in Rust block h={found_h} ===", flush=True)
    finally:
        for p in procs:
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except Exception:
                pass
        wait_errs = []
        for p in procs:
            try:
                p.wait(timeout=5)
            except Exception as e:
                wait_errs.append((getattr(p, "pid", None), repr(e)))
        for lf in log_files:
            try:
                lf.close()
            except Exception:
                pass
        if wait_errs:
            raise RuntimeError(f"drill 1d child process(es) failed to exit cleanly: {wait_errs}")


def main():
    raw_drills = os.environ.get("DRILLS", ",".join(ALL_DRILLS))
    only = [d.strip() for d in raw_drills.split(",") if d.strip()]
    if not only:
        raise SystemExit("DRILLS must select at least one drill from: " + ",".join(ALL_DRILLS))
    unknown = [d for d in only if d not in ALL_DRILLS]
    if unknown:
        raise SystemExit(f"unknown DRILLS entries {unknown}; expected subset of {list(ALL_DRILLS)}")

    owned_tmp = None
    if len(sys.argv) > 1:
        work = os.path.abspath(sys.argv[1])
        os.makedirs(work, exist_ok=True)
    else:
        owned_tmp = tempfile.mkdtemp(prefix="goose-drill-proto-rustnode-")
        work = owned_tmp
    goosenode_bin = (
        sys.argv[2]
        if len(sys.argv) > 2
        else os.environ.get("GOOSENODE", os.path.join(ROOT, "node", "target", "release", "goosenode"))
    )
    run_root = os.path.join(work, "fetch-runs")
    os.makedirs(run_root, exist_ok=True)

    _orig_net_init = harness.Net.__init__

    def _patched_net_init(self, *args, **kwargs):
        kwargs.setdefault("run_root", run_root)
        self.procs = {}
        self.relay = None
        try:
            return _orig_net_init(self, *args, **kwargs)
        except BaseException as exc:
            try:
                close_net(self)
            except Exception as cleanup_err:
                raise RuntimeError(
                    f"Net startup failed ({exc!r}) and partial-startup cleanup failed: {cleanup_err}"
                ) from exc
            raise

    harness.Net.__init__ = _patched_net_init
    harness.Net.close = close_net

    try:
        ran = 0
        if "1a" in only:
            run_scenario("1a-sc_basic", scenarios.sc_basic)
            ran += 1
        if "1b" in only:
            drill_1b_q3b2_live_keep_under_5min(run_root)
            ran += 1
        if "1c" in only:
            drill_1c_live_spam_and_wrong_sender_flood(run_root)
            ran += 1
        if "1d" in only:
            if not os.path.isfile(goosenode_bin):
                raise SystemExit(
                    f"goosenode binary not found at {goosenode_bin}; build it with "
                    "`cargo build --release -p goose-node --bin goosenode` or pass its path as arg 2 / GOOSENODE"
                )
            drill_1d_real_rust_goosenode_and_bridge(work, goosenode_bin)
            ran += 1
        assert ran == len(set(only)) and ran > 0
        print("=== DRILL_PROTOCOL_AND_RUSTNODE_LIVE: PASS ===", flush=True)
    finally:
        if owned_tmp:
            shutil.rmtree(owned_tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
