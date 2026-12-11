"""Portable live Goosecoin mainnet sync verification (read-only, non-mining, loopback-only).

Runs a real `goosenode --net goosecoin-main` binary against the public Goosecoin network, waits for
initial RandomX block download & verification (`ready == true`), cross-checks the synced tip and
header bytes against a healthy live peer reported by `/local/status`, tracks live new blocks
arriving on mainnet, verifies zero panics / zero solo-mining wakes, and verifies clean SIGTERM
shutdown plus database reopen.
"""

import json
import os
import signal
import socket
import subprocess
import sys
import time
import urllib.request
from pathlib import Path


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def http_json(url: str, headers: dict | None = None, timeout: float = 10.0):
    req = urllib.request.Request(url, headers=headers or {})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return resp.status, json.loads(resp.read().decode("utf-8"))


def start_node(bin_path: str, data_dir: Path, net: str, peers: list[str], log_file: Path):
    port = free_port()
    data_dir.mkdir(parents=True, exist_ok=True)
    fh = open(log_file, "ab")
    env = dict(os.environ)
    env["GOOSENODE_LOG"] = "debug"
    cmd = [
        bin_path,
        "--net",
        net,
        "--data",
        str(data_dir),
        "--listen",
        f"127.0.0.1:{port}",
    ]
    for peer in peers:
        cmd += ["--peer", peer]
    proc = subprocess.Popen(
        cmd,
        stdout=subprocess.PIPE,
        stderr=fh,
        env=env,
    )
    end = time.monotonic() + 30
    line = b""
    while time.monotonic() < end:
        line = proc.stdout.readline()
        if line.startswith(b"listening") or not line:
            break
    if not line.startswith(b"listening"):
        fh.close()
        tail = log_file.read_text(errors="replace")[-4000:] if log_file.exists() else ""
        raise RuntimeError(f"node failed to start: {line!r}\n{tail}")
    return proc, fh, port


def stop_node(proc, fh, label: str):
    if proc.poll() is None:
        proc.send_signal(signal.SIGTERM)
    try:
        rc = proc.wait(timeout=20)
    except subprocess.TimeoutExpired:
        proc.kill()
        rc = proc.wait(timeout=5)
    for x in (proc.stdout, fh):
        try:
            x.close()
        except OSError:
            pass
    if rc != 0:
        raise RuntimeError(f"{label} exited with non-zero rc={rc}")
    return rc


def main():
    if len(sys.argv) != 9:
        raise SystemExit(
            "usage: mainnet_sync_smoke.py <bin> <data_dir> <log_dir> <net> <peers_csv> <sync_timeout> <follow_blocks> <follow_timeout>"
        )
    bin_path, data_dir_s, log_dir_s, net, peers_csv, sync_to_s, follow_n_s, follow_to_s = sys.argv[1:9]
    seed_peers = [p.strip() for p in peers_csv.split(",") if p.strip()]
    data_dir = Path(data_dir_s)
    log_dir = Path(log_dir_s)
    sync_timeout = int(sync_to_s)
    follow_blocks = int(follow_n_s)
    follow_timeout = int(follow_to_s)

    log1 = log_dir / "node-sync.log"
    proc, fh, port = start_node(bin_path, data_dir, net, seed_peers, log1)
    base = f"http://127.0.0.1:{port}"
    token = (data_dir / "local-token").read_text().strip()
    local_hdrs = {"X-Goose-Token": token, "Host": f"127.0.0.1:{port}"}

    synced_h = 0
    synced_tip = ""
    peer_matched = None
    tracked_h = 0

    try:
        t0 = time.monotonic()
        last_print = -10.0
        while True:
            elapsed = time.monotonic() - t0
            if elapsed > sync_timeout:
                raise RuntimeError(f"timed out waiting for sync after {sync_timeout}s")
            st_code, st = http_json(f"{base}/api/status")
            assert st_code == 200 and st.get("ok") is True, st
            h = int(st["height"])
            ready = bool(st.get("ready"))
            peers = int(st.get("peers", 0))
            if elapsed - last_print >= 5.0 or (ready and h > 0):
                print(
                    f"[sync t={elapsed:.1f}s] height={h} ready={ready} peers={peers} tip={st['tip'][:16]}...",
                    flush=True,
                )
                last_print = elapsed
            if ready and h > 0 and peers >= 1:
                synced_h = h
                synced_tip = st["tip"]
                break
            time.sleep(1.0)

        # Cross-check synced block against a live connected peer discovered from /local/status
        _, lstat = http_json(f"{base}/local/status", headers=local_hdrs)
        assert lstat.get("mining") is False, f"unexpected mining=true on non-mining node: {lstat}"
        _, local_blk = http_json(f"{base}/api/block?height={synced_h}")
        assert local_blk["id"] == synced_tip, (local_blk["id"], synced_tip)

        peer_urls = [
            p["address"]
            for p in lstat.get("peers", [])
            if isinstance(p, dict) and p.get("address") and p.get("ok") is True
        ]
        print(f"[peers] healthy connected peers reported by /local/status: {len(peer_urls)}", flush=True)
        for purl in peer_urls:
            try:
                _, pblk = http_json(f"{purl.rstrip('/')}/api/block?height={synced_h}", timeout=10.0)
                if pblk.get("ok") and pblk.get("id") == synced_tip and pblk.get("header") == local_blk["header"]:
                    peer_matched = purl
                    print(
                        f"[cross-check] EXACT tip & header match at height={synced_h} with live peer {purl}",
                        flush=True,
                    )
                    break
            except Exception as exc:
                print(f"[cross-check] peer {purl} query skipped: {exc}", flush=True)
        assert peer_matched is not None, f"could not cross-check height {synced_h} against any peer: {peer_urls}"

        # Track live new mainnet blocks arriving after initial sync
        target_h = synced_h + follow_blocks
        t_follow = time.monotonic()
        last_fprint = 0.0
        while True:
            dt = time.monotonic() - t_follow
            if dt > follow_timeout:
                raise RuntimeError(f"timed out waiting for {follow_blocks} new live block(s) past {synced_h}")
            _, st = http_json(f"{base}/api/status")
            h = int(st["height"])
            if h >= target_h:
                tracked_h = h
                print(
                    f"[live-follow +{dt:.1f}s] tracked live mainnet tip advance {synced_h} -> {tracked_h} "
                    f"(tip={st['tip'][:16]}..., ready={st.get('ready')}, peers={st.get('peers')})",
                    flush=True,
                )
                break
            if dt - last_fprint >= 15.0:
                print(
                    f"[live-follow +{dt:.1f}s] waiting for height>={target_h} (current={h}, peers={st.get('peers')})",
                    flush=True,
                )
                last_fprint = dt
            time.sleep(2.0)
    finally:
        stop_node(proc, fh, "node-sync")

    text1 = log1.read_text(errors="replace")
    assert "node stopped" in text1, "missing 'node stopped' on clean SIGTERM"
    assert "panicked at" not in text1 and "failed in its tick" not in text1, "panic detected in sync log"
    assert "the core did not take our own block" not in text1, "unexpected own-block error"
    assert "solo job " not in text1, "non-mining mainnet node unexpectedly entered SoloMining!"

    # Verify clean DB reopen on the same data directory
    log2 = log_dir / "node-reopen.log"
    proc2, fh2, port2 = start_node(bin_path, data_dir, net, seed_peers, log2)
    try:
        _, st2 = http_json(f"http://127.0.0.1:{port2}/api/status")
        h2 = int(st2["height"])
        assert h2 >= tracked_h, f"reopened height {h2} < tracked height {tracked_h}"
        print(f"[reopen] persisted chain reloaded cleanly at height={h2} tip={st2['tip'][:16]}...", flush=True)
    finally:
        stop_node(proc2, fh2, "node-reopen")

    text2 = log2.read_text(errors="replace")
    assert "node stopped" in text2 and "panicked at" not in text2 and "solo job " not in text2
    print(
        f"[SUMMARY] net={net} synced_height={synced_h} tracked_height={tracked_h} "
        f"peer_match={peer_matched} solo_jobs=0 panics=0 reopen_ok=True",
        flush=True,
    )


if __name__ == "__main__":
    main()
