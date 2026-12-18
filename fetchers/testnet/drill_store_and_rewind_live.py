#!/usr/bin/env python3
"""Live 3-oracle (Fetchers A, B, and C) deploy-secret and store/tip-rewind durability drill.

Verifies on real OS processes:
  1. fetchers/deploy/start.py write_secret_conf neutralizes a pre-planted world-writable
     directory and symlink trap without writing to the symlink target.
  2. Across live Fetchers A, B, and C (real processes + relay + node), a victim's signed
     KEEP record persisted verbatim to records.json (with exact max_tip & max_tip_id) survives:
       - Phase A: a same-height reorg (depth=2, extra=0) while E2 is buried safely below the
                  reorg depth (verifying E2's waiting move remains intact on the replacement branch,
                  all 3 fetchers observe the replaced max_tip_id at the same height, and all 3
                  raise keep_prune_floor > paused_tip_1 without dropping the keep),
       - Progression past Phase A's floor (proving Phase B raises an independent, higher floor),
       - Phase B: a deep rewind (>=40 blocks) strictly BEFORE E2's height (target_tip < r2['height']),
                  verifying all 3 fetchers observe exact target_tip, raise a brand-new
                  keep_prune_floor > paused_tip_2 > floor_a, and retain the exact held KEEP bytes, AND
       - Phase C: SIGKILL + restart of all 3 fetchers while rewound at target_tip, followed by
                  stepping the rewound view forward by 2 blocks (still < r2['height']) so each
                  restarted fetcher executes live note_tip/maintain/sweep in memory and proves
                  max_tip, keep_prune_floor, and the exact held KEEP bytes were reloaded into memory,
     and cancels the thief's waiting move on-chain in E3 with an explicit KEEP (how=2) confirmation.

Usage:
  python3 fetchers/testnet/drill_store_and_rewind_live.py [work_dir]
"""
import json
import os
import shutil
import signal
import stat
import sys
import tempfile
import time

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
for p in (ROOT, os.path.join(ROOT, "chain3"), os.path.join(ROOT, "fetchers", "testnet")):
    if p not in sys.path:
        sys.path.insert(0, p)

import harness
import scenarios
from fetchers.deploy import start as deploy_start
from goose3.chain import Wallet


def close_net(net):
    if net is None or getattr(net, "_closed", False):
        return
    net._closed = True
    procs = list(getattr(net, "procs", {}).values())
    try:
        if getattr(net, "relay", None) is not None:
            net.close()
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


def is_valid_block_id(val):
    return isinstance(val, str) and len(val) == 64 and all(c in "0123456789abcdef" for c in val) and val != "00" * 32


def has_exact_held_keep_on_disk(rec_json, keep_hex):
    """Require the exact submitted KEEP bytes in the held (not set-aside) section of records.json."""
    keeps = rec_json.get("keeps")
    if isinstance(keeps, list) and any(isinstance(item, str) and item == keep_hex for item in keeps):
        return True
    records = rec_json.get("records")
    if isinstance(records, list):
        for item in records:
            if (
                isinstance(item, dict)
                and item.get("state") == "held"
                and item.get("type") == "keep"
                and item.get("hex") == keep_hex
            ):
                return True
    return False


def status_keeps_count(st):
    held = st.get("held")
    if isinstance(held, dict):
        return int(held.get("keeps", 0))
    if isinstance(held, (list, tuple)) and len(held) >= 2:
        return int(held[1])
    return 0


def drill_write_secret_conf(work):
    sec_dir = os.path.join(work, "sec_a")
    os.makedirs(sec_dir, mode=0o777, exist_ok=True)
    os.chmod(sec_dir, 0o777)
    decoy = os.path.join(work, "decoy.txt")
    with open(decoy, "w", encoding="utf-8") as f:
        f.write("untouched")
    target = os.path.join(sec_dir, "conf.json")
    if os.path.lexists(target):
        os.unlink(target)
    os.symlink(decoy, target)
    conf_written = deploy_start.write_secret_conf(sec_dir, {"secret_hex": "11" * 32})
    assert open(decoy, encoding="utf-8").read() == "untouched", "symlink target was modified"
    assert stat.S_IMODE(os.lstat(sec_dir).st_mode) == 0o700, "secret dir must be hardened to 0700"
    assert stat.S_IMODE(os.lstat(conf_written).st_mode) == 0o600, "conf.json must be 0600"
    assert not os.path.islink(conf_written), "conf.json must replace symlink with regular file"
    print("  [PASS] deploy/start.py write_secret_conf neutralized world-writable dir + symlink trap", flush=True)


def drill_live_rewind_and_sigkill_keep_survival(run_root):
    print("=== [Drill] Live 3-oracle (A+B+C) same-height reorg -> deep pre-E2 rewind -> SIGKILL restart ===", flush=True)
    t0 = time.time()
    net = None
    try:
        net = _SafeNet(
            "store-rewind-abc",
            impls=("a", "b", "c"),
            scale=60.0,
            base_port=18100,
            overrides={"REBIND_BLOCKS": 240},
            run_root=run_root,
        )
        net.wait_height(70)
        victim = harness.Account(310001, 7001, credit="500.0")
        other = harness.Account(310002, 7002, credit="200.0")
        base = harness.base_users()

        # E1: link victim and other normally.
        T1 = scenarios.publish_now(net, base + [victim.row(), other.row()])
        tip = net.tip()
        wp = harness.WalletPost(net)
        wp.add(victim.uid, harness.request(net.p, victim.uid, victim.w, tip), "request", sender="198.51.100.11")
        wp.add(other.uid, harness.request(net.p, other.uid, other.w, tip), "request", sender="198.51.100.12")
        r1 = scenarios.wait_included(net, T1)
        linked_uids = {c[0] for c in r1["confirms"]}
        assert victim.uid in linked_uids and other.uid in linked_uids, f"E1 failed: {r1}"
        print(f"  [PASS] E1 linked both accounts at h={r1['height']}", flush=True)

        # E2: open a thief's waiting move on victim, then bury E2 at least 5 blocks deep so a depth=2 reorg
        # cannot remove E2's snapshot block.
        thief_w = Wallet.from_int(7999)
        victim_orig_w = victim.w
        victim.name_code_addr = thief_w.addr
        victim.credit = "600.0"
        T2 = T1 + 3600
        net.wait_until(lambda: net.now() >= T2 + 2280, 7200, 30, "E2 time")
        net.publish(T2, users=base + [victim.row(), other.row()], tables_delay=2280, user_delay=2280)
        tip2 = net.tip()
        wp.add(victim.uid, harness.request(net.p, victim.uid, thief_w, tip2), "request", sender="203.0.113.99")
        r2 = scenarios.wait_included(net, T2)
        u_after_e2 = net.users()["users"].get(str(victim.uid))
        assert u_after_e2 and u_after_e2["move_to"] == thief_w.addr.hex(), f"expected waiting move on victim: {u_after_e2}"
        net.wait_height(r2["height"] + 5, "bury E2 safely below depth=2 reorg")
        print(f"  [PASS] E2 opened thief waiting move on victim at h={r2['height']} (buried >= 5 blocks)", flush=True)

        net.wait_until(
            lambda: all(net.status(i).get("tip", 0) >= r2["height"] + 5 for i in (0, 1, 2)),
            3600,
            10,
            "all 3 fetchers sync past buried E2",
        )

        # Victim submits signed KEEP record to all 3 fetchers (A, B, C).
        tip_keep = min(net.status(i)["tip"] for i in (0, 1, 2))
        keep_rec = harness.keep(net.p, victim.uid, victim_orig_w, tip_keep)
        keep_hex = keep_rec.encode().hex()
        for i in (0, 1, 2):
            res = net.submit(keep_rec, "keep", sender="198.51.100.55", only=[i])
            assert i in res and res[i].get("result") in ("taken", "known", "set_aside", "queued"), (
                f"submit keep to fetcher {i} failed: {res}"
            )

        # Pause mining so tip and tip_id are stable while verifying persistence and Phase A same-height reorg.
        net.ctl("pause", {"paused": True})
        paused_tip_info = harness.http("GET", net.node_url + "/tip")
        paused_tip_1 = int(paused_tip_info["height"])
        paused_tip_id = paused_tip_info["id"]
        assert paused_tip_1 >= r2["height"] + 5, f"expected E2 buried >= 5 blocks: tip={paused_tip_1} e2={r2['height']}"
        assert is_valid_block_id(paused_tip_id), f"unexpected paused tip id: {paused_tip_info}"

        def all_flushed_at(want_tip, want_tid=None):
            for i in (0, 1, 2):
                p_rec = os.path.join(net.dir, f"f{i}", "records.json")
                if not os.path.exists(p_rec):
                    return False
                try:
                    d = json.load(open(p_rec, encoding="utf-8"))
                except Exception:
                    return False
                if not isinstance(d, dict):
                    return False
                if d.get("max_tip") != want_tip:
                    return False
                if want_tid is not None and d.get("max_tip_id") != want_tid:
                    return False
                if not has_exact_held_keep_on_disk(d, keep_hex):
                    return False
                if status_keeps_count(net.status(i)) < 1:
                    return False
            return True

        net.wait_until(
            lambda: all_flushed_at(paused_tip_1, paused_tip_id),
            3600,
            10,
            "all 3 fetchers persist exact held keep + max_tip + max_tip_id",
        )
        print(f"  [PASS] All 3 fetchers persisted exact held keep + max_tip={paused_tip_1} + max_tip_id={paused_tip_id[:16]}", flush=True)

        # Phase A: Same-height reorg ONLY (lag=0). Confirm E2 waiting move stays intact on replacement branch,
        # each fetcher observes the replaced tip_id at the same height, raises keep_prune_floor > paused_tip_1,
        # and retains the exact held keep in memory and on disk.
        net.ctl("reorg", {"depth": 2, "extra": 0, "drop_snapshots": False})
        reorg_tip_info = harness.http("GET", net.node_url + "/tip")
        assert int(reorg_tip_info["height"]) == paused_tip_1, f"expected same-height reorg: {reorg_tip_info}"
        reorg_tip_id = reorg_tip_info["id"]
        assert is_valid_block_id(reorg_tip_id) and reorg_tip_id != paused_tip_id, (
            f"reorg must replace tip id at h={paused_tip_1}: old={paused_tip_id} new={reorg_tip_id}"
        )
        u_after_reorg = net.users()["users"].get(str(victim.uid))
        assert u_after_reorg and u_after_reorg["move_to"] == thief_w.addr.hex(), (
            f"Phase A: depth=2 reorg disturbed E2 waiting move: {u_after_reorg}"
        )

        def all_observed_same_height_reorg():
            for i in (0, 1, 2):
                p_rec = os.path.join(net.dir, f"f{i}", "records.json")
                try:
                    d = json.load(open(p_rec, encoding="utf-8"))
                except Exception:
                    return False
                if (
                    d.get("max_tip") != paused_tip_1
                    or d.get("max_tip_id") != reorg_tip_id
                    or d.get("keep_prune_floor", 0) <= paused_tip_1
                ):
                    return False
            return True

        net.wait_until(all_observed_same_height_reorg, 3600, 10, "all 3 fetchers observe same-height replacement tip_id")
        floor_a = {}
        for i in (0, 1, 2):
            st = net.status(i)
            rec_json = json.load(open(os.path.join(net.dir, f"f{i}", "records.json"), encoding="utf-8"))
            floor_a[i] = int(rec_json["keep_prune_floor"])
            assert status_keeps_count(st) >= 1, f"Phase A: fetcher {i} dropped in-memory keep on same-height reorg: {st}"
            assert has_exact_held_keep_on_disk(rec_json, keep_hex), f"Phase A: fetcher {i} lost exact held disk keep: {rec_json}"
        print(f"  [PASS] Phase A: same-height reorg ({paused_tip_id[:12]} -> {reorg_tip_id[:12]} at h={paused_tip_1}) raised floor={floor_a} & preserved keep", flush=True)

        # Advance chain past Phase A's keep_prune_floor so Phase B proves an independent, strictly higher floor.
        net.ctl("pause", {"paused": False})
        net.wait_height(max(floor_a.values()) + 6, "advance past Phase A keep_prune_floor")
        net.ctl("pause", {"paused": True})
        paused_tip_2_info = harness.http("GET", net.node_url + "/tip")
        paused_tip_2 = int(paused_tip_2_info["height"])
        paused_tip_2_id = paused_tip_2_info["id"]
        assert paused_tip_2 > max(floor_a.values()), f"expected tip > floor_a: {paused_tip_2} vs {floor_a}"
        net.wait_until(
            lambda: all_flushed_at(paused_tip_2, paused_tip_2_id),
            3600,
            10,
            "all 3 fetchers flush advanced tip past Phase A floor",
        )

        # Phase B: Deep rewind strictly BEFORE E2's height (target_tip < r2['height'], lag >= 40).
        # Verify all 3 fetchers observe exact target_tip, raise a BRAND-NEW keep_prune_floor > paused_tip_2 > floor_a,
        # and retain exact held keep in memory and on disk.
        target_tip = min(r2["height"] - 15, paused_tip_2 - 40)
        assert target_tip > 0 and target_tip < r2["height"], f"invalid pre-E2 rewind target: {target_tip} vs E2={r2['height']}"
        rewind_lag = paused_tip_2 - target_tip
        assert rewind_lag >= 40, f"expected >=40-block rewind, got {rewind_lag}"
        for i in (0, 1, 2):
            net.ctl("view", {"view": f"v{i}", "lag": rewind_lag})

        def all_observed_rewind():
            for i in (0, 1, 2):
                st = net.status(i)
                if st.get("tip") != target_tip:
                    return False
                p_rec = os.path.join(net.dir, f"f{i}", "records.json")
                try:
                    d = json.load(open(p_rec, encoding="utf-8"))
                except Exception:
                    return False
                if d.get("max_tip") != paused_tip_2 or d.get("keep_prune_floor", 0) <= paused_tip_2:
                    return False
            return True

        net.wait_until(all_observed_rewind, 3600, 10, "all 3 fetchers observe pre-E2 rewind + new keep_prune_floor")
        floor_b = {}
        for i in (0, 1, 2):
            st = net.status(i)
            rec_json = json.load(open(os.path.join(net.dir, f"f{i}", "records.json"), encoding="utf-8"))
            floor_b[i] = int(rec_json["keep_prune_floor"])
            assert floor_b[i] > paused_tip_2 > floor_a[i], (
                f"Phase B floor must exceed paused_tip_2 and floor_a: {floor_b[i]} vs {paused_tip_2} vs {floor_a[i]}"
            )
            assert status_keeps_count(st) >= 1, f"Phase B: fetcher {i} lost in-memory keep on rewind: {st}"
            assert has_exact_held_keep_on_disk(rec_json, keep_hex), f"Phase B: fetcher {i} lost exact held disk keep: {rec_json}"
        print(f"  [PASS] Phase B: {rewind_lag}-block rewind to h={target_tip} (< E2={r2['height']}) raised new floor={floor_b} & preserved exact keep", flush=True)

        # Phase C: SIGKILL all 3 fetchers, record a distinguishable sentinel keep_prune_floor = paused_tip_2 + 50
        # (strictly higher than the auto-reconstructed max_tip + base_depth = paused_tip_2 + 12) in records.json,
        # restart all 3 while still rewound at target_tip < r2['height'], then step lag forward by 2 blocks
        # (still < r2['height']) so every restarted process executes live note_tip()/maintain()/sweep() in memory.
        # If any process failed to reload keep_prune_floor into memory, note_tip(target_tip + 2) would compute
        # new_floor = max(0, paused_tip_2 + 12) = paused_tip_2 + 12, set dirty=True, and overwrite records.json
        # down from sentinel_floor to paused_tip_2 + 12.
        for i in (0, 1, 2):
            net.stop_fetcher(i)
        sentinel_floor = paused_tip_2 + 50
        assert sentinel_floor > max(floor_b.values()), (
            f"sentinel_floor {sentinel_floor} must strictly exceed auto-reconstructed floor_b {floor_b}"
        )
        for i in (0, 1, 2):
            p_rec = os.path.join(net.dir, f"f{i}", "records.json")
            rec_json = json.load(open(p_rec, encoding="utf-8"))
            rec_json["keep_prune_floor"] = sentinel_floor
            with open(p_rec + ".tmp", "w", encoding="utf-8") as f:
                json.dump(rec_json, f)
                f.flush()
                os.fsync(f.fileno())
            os.replace(p_rec + ".tmp", p_rec)
        for i in (0, 1, 2):
            net.start_fetcher(i)
        net.wait_until(
            lambda: all(
                net.status(i).get("tip") == target_tip and status_keeps_count(net.status(i)) >= 1
                for i in (0, 1, 2)
            ),
            3600,
            10,
            "restarted fetchers sync exact rewound tip with keep loaded in memory",
        )
        stepped_tip = target_tip + 2
        assert stepped_tip < r2["height"], f"stepped tip must stay below E2: {stepped_tip} vs {r2['height']}"
        for i in (0, 1, 2):
            net.ctl("view", {"view": f"v{i}", "lag": rewind_lag - 2})
        net.wait_until(
            lambda: all(net.status(i).get("tip") == stepped_tip for i in (0, 1, 2)),
            3600,
            10,
            "restarted fetchers process live rewound tip step (+2 blocks)",
        )
        # Allow any post-tip flusher cycle (0.5s–1.0s) to run before checking persisted state.
        time.sleep(1.5)
        for i in (0, 1, 2):
            st = net.status(i)
            rec_json = json.load(open(os.path.join(net.dir, f"f{i}", "records.json"), encoding="utf-8"))
            assert status_keeps_count(st) >= 1, f"Phase C: fetcher {i} dropped live keep after restart step: {st}"
            assert has_exact_held_keep_on_disk(rec_json, keep_hex), f"Phase C: fetcher {i} lost exact held disk keep: {rec_json}"
            assert rec_json.get("max_tip") == paused_tip_2, (
                f"Phase C: fetcher {i} did not reload max_tip into memory (overwrote to {rec_json.get('max_tip')})"
            )
            assert rec_json.get("keep_prune_floor") == sentinel_floor, (
                f"Phase C: fetcher {i} did not reload sentinel keep_prune_floor={sentinel_floor} into memory (got {rec_json.get('keep_prune_floor')})"
            )
        print(f"  [PASS] Phase C: SIGKILL + restart + live pre-E2 tip step (h={stepped_tip}) proved in-memory max_tip & sentinel floor={sentinel_floor} reload across A, B, C", flush=True)

        # Phase D: Restore views, advance past max(REBIND_BLOCKS, sentinel_floor), publish E3, and prove thief's move is cancelled on-chain
        # with an explicit KEEP (how=2) confirmation.
        for i in (0, 1, 2):
            net.ctl("view", {"view": f"v{i}", "lag": 0})
        net.ctl("pause", {"paused": False})
        net.wait_height(max(r2["height"] + 260, sentinel_floor + 5), "past REBIND_BLOCKS and sentinel floor")
        T3 = T2 + 3600
        net.wait_until(lambda: net.now() >= T3 + 2280, 14400, 30, "E3 time")
        net.publish(T3, users=base + [victim.row(), other.row()], tables_delay=2280, user_delay=2280)
        r3 = scenarios.wait_included(net, T3)
        u_after_e3 = net.users()["users"].get(str(victim.uid))
        assert [victim.uid, victim_orig_w.addr.hex(), 2] in r3["confirms"], (
            f"expected victim KEEP (how=2) confirmation in E3 snapshot confirms: r3={r3}"
        )
        assert u_after_e3["addr"] == victim_orig_w.addr.hex(), (
            f"thief stole victim account despite surviving keep! u={u_after_e3} r3={r3}"
        )
        assert u_after_e3["move_to"] == ("00" * 32), f"keep did not cancel waiting move! u={u_after_e3}"
        dt = round(time.time() - t0, 1)
        print(f"=== [Drill] PASS ({dt}s): surviving keep confirmed (how=2) & cancelled thief move on-chain at h={r3['height']} ===", flush=True)
    finally:
        close_net(net)


def main():
    owned_tmp = None
    if len(sys.argv) > 1:
        work = os.path.abspath(sys.argv[1])
        os.makedirs(work, exist_ok=True)
    else:
        owned_tmp = tempfile.mkdtemp(prefix="goose-drill-store-rewind-")
        work = owned_tmp
    try:
        drill_write_secret_conf(work)
        run_root = os.path.join(work, "fetch-runs")
        os.makedirs(run_root, exist_ok=True)
        drill_live_rewind_and_sigkill_keep_survival(run_root)
        print("=== DRILL_STORE_AND_REWIND_LIVE: PASS ===", flush=True)
    finally:
        if owned_tmp:
            shutil.rmtree(owned_tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
