"""Portable multi-process adversarial regtest suite for goose-node solo-mining fast wake.

Designed to run against any local clone of plzgib/goosecoin with zero hardcoded host paths:
  GOOSE_REPO=/path/to/goosecoin \
  GOOSENODE_BIN=/path/to/goosenode \
  python3 -m pytest -v -s adversarial_regtest.py

Optional environment variables:
  GOOSENODE_CONTROL_BIN  Path to an unpatched/control goosenode (without Option C+ future gate)
                         to prove A0 reproduces the "held" flood before the fix.
  GOOSENODE_CANARY_BIN   Path to a goosenode built with block-text + canary patch to verify A6.
  ADV_LOG_DIR            If set, copies every node's stderr log there for post-run inspection.
"""

import json
import os
import shutil
import signal
import socket
import struct
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest


def _find_repo() -> Path:
    env = os.environ.get("GOOSE_REPO")
    if env:
        p = Path(env).resolve()
        if (p / "chain3" / "goose3").is_dir():
            return p
    for cand in (Path.cwd(), Path.cwd().parent, Path(__file__).resolve().parent):
        if (cand / "chain3" / "goose3").is_dir():
            return cand.resolve()
    raise RuntimeError("Set GOOSE_REPO to a goosecoin repository checkout containing chain3/goose3")


REPO = _find_repo()
CHAIN3 = REPO / "chain3"
NODENET = CHAIN3 / "tests" / "nodenet"
for _p in (str(NODENET), str(CHAIN3)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from goose3 import chain as gchain, codec, crypto  # noqa: E402
from goose3.params import MAX, get_params  # noqa: E402
from goosenode.mine.pool import signin_context, signin_message  # noqa: E402
from harness import call, wait_until  # noqa: E402

NET = "goosecoin-3-test"
GOOSE_BIN = os.environ.get("GOOSENODE_BIN") or str(REPO / "node" / "target" / "release" / "goosenode")
CONTROL_BIN = os.environ.get("GOOSENODE_CONTROL_BIN") or ""
CANARY_BIN = os.environ.get("GOOSENODE_CANARY_BIN") or ""
ADV_LOG_DIR = os.environ.get("ADV_LOG_DIR") or ""


def free_port(host: str = "127.0.0.1") -> int:
    with socket.socket() as s:
        s.bind((host, 0))
        return s.getsockname()[1]


def http_call(
    host: str,
    port: int,
    method: str,
    path: str,
    body=None,
    headers: dict | None = None,
    source: str | None = None,
    raw_body: bytes | None = None,
    timeout: float = 10.0,
):
    """Minimal HTTP/1.1 JSON client supporting arbitrary loopback hosts (e.g. 127.0.0.2)."""
    if host == "127.0.0.1":
        return call(port, method, path, body=body, headers=headers, source=source or "127.0.0.1", raw_body=raw_body)
    s = socket.socket()
    s.settimeout(timeout)
    if source:
        s.bind((source, 0))
    s.connect((host, port))
    try:
        hdrs = {"Host": f"{host}:{port}", "Connection": "close"}
        if headers:
            hdrs.update(headers)
        data = b""
        if body is not None:
            data = json.dumps(body).encode("utf-8")
            hdrs.setdefault("Content-Type", "application/json")
        if raw_body is not None:
            data = raw_body
        if method == "POST":
            hdrs["Content-Length"] = str(len(data))
        head = f"{method} {path} HTTP/1.1\r\n" + "".join(f"{k}: {v}\r\n" for k, v in hdrs.items()) + "\r\n"
        s.sendall(head.encode("latin-1") + data)
        chunks = []
        while True:
            d = s.recv(65536)
            if not d:
                break
            chunks.append(d)
    finally:
        s.close()
    raw = b"".join(chunks)
    if b"\r\n\r\n" not in raw:
        return None
    head_b, _, body_b = raw.partition(b"\r\n\r\n")
    lines = head_b.decode("latin-1").split("\r\n")
    status = int(lines[0].split()[1])
    rh = {}
    for ln in lines[1:]:
        k, _, v = ln.partition(":")
        rh[k.strip().lower()] = v.strip()
    try:
        return status, rh, json.loads(body_b)
    except ValueError:
        return status, rh, body_b


def param_flags(tp: dict) -> list[str]:
    out = []
    for k, v in tp.items():
        out += ["--test-param", f"{k}={v}"]
    return out


class RustNode:
    """One real `goosenode` child process bound strictly to a loopback address (127.0.0.x)."""

    def __init__(
        self,
        binary: str,
        base_dir: Path,
        name: str,
        *,
        genesis_time: int,
        tp: dict,
        host: str = "127.0.0.1",
        public: bool = True,
        alone: bool = False,
        discovery: bool = False,
        peers: tuple[str, ...] = (),
        clock_offset: int = 0,
        sync_every: float = 0.25,
        rate_scale: float = 100.0,
        extra: tuple[str, ...] = (),
        env_extra: dict | None = None,
        log_suffix: str = "",
    ):
        self.binary = binary
        self.name = name
        self.host = host
        self.data = base_dir / name
        self.port = free_port(host)
        self.url = f"http://{host}:{self.port}"
        self.log_path = base_dir / f"{name}{log_suffix}.log"
        self.env_extra = dict(env_extra or {})
        self.args = [
            binary,
            "--net",
            NET,
            "--data",
            str(self.data),
            "--listen",
            f"{host}:{self.port}",
            "--genesis-time",
            str(genesis_time),
            "--clock-offset",
            str(clock_offset),
            "--sync-every",
            str(sync_every),
            "--rate-scale",
            str(rate_scale),
            "--allow-private-peers",
        ]
        if not discovery:
            self.args.append("--no-discovery")
        self.args += param_flags(tp)
        if public:
            self.args.append("--public")
        if alone:
            self.args.append("--alone")
        for peer in peers:
            self.args += ["--peer", peer]
        self.args += list(extra)
        self.proc = None
        self._log_fh = None

    def start(self, wait: float = 20.0, expect_fail: bool = False):
        self.data.mkdir(parents=True, exist_ok=True)
        self._log_fh = open(self.log_path, "ab")
        env = dict(os.environ)
        env["GOOSENODE_LOG"] = "debug"
        env.update(self.env_extra)
        self.proc = subprocess.Popen(
            self.args,
            stdout=subprocess.PIPE,
            stderr=self._log_fh,
            env=env,
        )
        if expect_fail:
            rc = self.proc.wait(timeout=wait)
            self._close_handles()
            return rc
        line = b""
        end = time.monotonic() + wait
        while time.monotonic() < end:
            line = self.proc.stdout.readline()
            if line.startswith(b"listening") or not line:
                break
        assert line.startswith(b"listening"), (self.name, line, self.read_log()[-4000:])
        return self

    def _close_handles(self):
        for fh in (self.proc.stdout if self.proc else None, self._log_fh):
            if fh is not None:
                try:
                    fh.close()
                except OSError:
                    pass
        self._log_fh = None

    def stop(self, sig=signal.SIGTERM, timeout: float = 15.0) -> int | None:
        if self.proc is None:
            return None
        if self.proc.poll() is None:
            self.proc.send_signal(sig)
        try:
            rc = self.proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            rc = self.proc.wait(timeout=5)
        self._close_handles()
        self._archive_log()
        return rc

    def _archive_log(self):
        if ADV_LOG_DIR and self.log_path.exists():
            dst_dir = Path(ADV_LOG_DIR)
            dst_dir.mkdir(parents=True, exist_ok=True)
            dst = dst_dir / f"{self.log_path.parent.name}-{self.log_path.name}"
            try:
                shutil.copy2(self.log_path, dst)
            except OSError:
                pass

    def read_log(self) -> str:
        try:
            return self.log_path.read_bytes().decode("latin-1")
        except OSError:
            return ""

    def kill(self) -> int | None:
        return self.stop(sig=signal.SIGKILL, timeout=5.0)

    def local_headers(self) -> dict:
        token = (self.data / "local-token").read_text().strip()
        return {"X-Goose-Token": token, "Host": f"127.0.0.1:{self.port}"}

    def status(self):
        r = http_call(self.host, self.port, "GET", "/api/status")
        return r[2] if r and r[0] == 200 else None

    def local_status(self):
        r = http_call(self.host, self.port, "GET", "/local/status", headers=self.local_headers())
        return r[2] if r and r[0] == 200 else None

    def set_mining(self, on: bool, threads: int, miner_hex: str):
        r = http_call(
            self.host,
            self.port,
            "POST",
            "/local/mining",
            {"on": on, "threads": threads, "miner": miner_hex},
            headers=self.local_headers(),
        )
        assert r is not None and r[0] == 200 and r[2].get("ok") is True, (self.name, r)
        return r[2]

    def tip(self):
        s = self.status()
        return None if s is None else (int(s["height"]), s["tip"])

    def account(self, addr_hex: str):
        r = http_call(self.host, self.port, "GET", f"/api/account?addr={addr_hex}")
        assert r is not None and r[0] == 200 and r[2].get("ok") is True, (self.name, r)
        return r[2]

    def block_at(self, height: int):
        r = http_call(self.host, self.port, "GET", f"/api/block?height={height}")
        assert r is not None and r[0] == 200 and r[2].get("ok") is True, (self.name, r)
        return r[2]

    def p2p_peers(self) -> list[str]:
        r = http_call(self.host, self.port, "GET", "/p2p/peers")
        assert r is not None and r[0] == 200 and r[2].get("ok") is True, (self.name, r)
        return list(r[2].get("peers", []))

    def state_root(self) -> str:
        t = self.tip()
        assert t is not None
        blk = self.block_at(t[0])
        return codec.decode_header(bytes.fromhex(blk["header"])).state_root.hex()

    def post_headers(self, headers: list[bytes], source: str = "127.0.0.9"):
        r = http_call(
            self.host,
            self.port,
            "POST",
            "/p2p/headers",
            {"headers": [h.hex() for h in headers]},
            source=source,
        )
        return r[2] if r and r[0] == 200 and isinstance(r[2], dict) else r

    def post_block(self, raw: bytes, source: str = "127.0.0.9"):
        r = http_call(self.host, self.port, "POST", "/p2p/block", {"block": raw.hex()}, source=source)
        return r[2]["status"] if r and r[0] == 200 and isinstance(r[2], dict) else r

    def post_tx(self, tx, source: str = "127.0.0.9"):
        r = http_call(self.host, self.port, "POST", "/api/tx", {"tx": tx.encode().hex()}, source=source)
        assert r is not None and r[0] == 200, (self.name, r)
        return r[2]


class Cluster:
    def __init__(self, base_dir: Path):
        self.base_dir = base_dir
        self.nodes: list[RustNode] = []

    def add(self, node: RustNode) -> RustNode:
        self.nodes.append(node)
        return node

    def close(self):
        for n in reversed(self.nodes):
            n.stop()


@pytest.fixture
def cluster(tmp_path):
    c = Cluster(tmp_path)
    yield c
    c.close()


def _sign_pool(p, w, expiry: int, pool_name: str) -> bytes:
    return crypto.sign(w.sk, signin_message(p, pool_name, expiry), signin_context(p))


def _assert_no_own_block_errors(node: RustNode):
    log = node.read_log()
    bad = [ln for ln in log.splitlines() if "the core did not take our own block" in ln]
    assert not bad, f"{node.name} had {len(bad)} own-block error(s): {bad[:5]}"
    panics = [ln for ln in log.splitlines() if "panicked at" in ln or "failed in its tick" in ln]
    assert not panics, f"{node.name} panicked: {panics[:5]}"


# ============================================================================
# A0: Positive control — prove attack breaks unpatched v2 (without Option C+)
# ============================================================================
def test_A0_control_v2_without_option_c_plus_floods_held(cluster):
    if not CONTROL_BIN or not os.access(CONTROL_BIN, os.X_OK):
        pytest.skip("GOOSENODE_CONTROL_BIN not provided")
    now = int(time.time())
    genesis = now - 120
    tp = {"START_TARGET": MAX >> 7, "POW_LIMIT": MAX >> 4}
    w0 = gchain.Wallet.from_int(7000)

    ctrl = cluster.add(
        RustNode(
            CONTROL_BIN,
            cluster.base_dir,
            "v2-control",
            genesis_time=genesis,
            tp=tp,
            alone=True,
            extra=("--mine", w0.addr.hex(), "--threads", "2"),
        )
    ).start()

    ok = wait_until(
        lambda: ctrl.read_log().count("the core did not take our own block: held") >= 5,
        seconds=12,
        step=0.1,
    )
    ctrl.stop()
    held_lines = ctrl.read_log().count("the core did not take our own block: held")
    print(f"[A0 control] unpatched v2 held-error lines within <=12s: {held_lines}")
    assert ok and held_lines >= 5, (
        f"Expected unpatched v2 control to flood 'held' errors on MAX>>7, saw {held_lines}"
    )


# ============================================================================
# A1: Easy-target future_limit (+120s) flood + concurrent API latency + live tx
# ============================================================================
def test_A1_easy_target_future_limit_flood_api_liveness_and_tx(cluster):
    assert os.access(GOOSE_BIN, os.X_OK), f"missing executable {GOOSE_BIN}"
    now = int(time.time())
    genesis = now - 120
    tp = {"START_TARGET": MAX >> 7, "POW_LIMIT": MAX >> 4}
    p = get_params(NET, genesis_time=genesis, **tp)
    w0 = gchain.Wallet.from_int(7001)
    w1 = gchain.Wallet.from_int(7002)

    seed = cluster.add(RustNode(GOOSE_BIN, cluster.base_dir, "a1-seed", genesis_time=genesis, tp=tp, alone=True)).start()
    solo = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a1-solo",
            genesis_time=genesis,
            tp=tp,
            peers=(seed.url,),
            extra=("--mine", w0.addr.hex(), "--threads", "2"),
        )
    ).start()

    # Continuously probe /api/status and /local/status while solo bursts past height 121
    stop_probe = threading.Event()
    latencies_ms: list[float] = []
    probe_errors: list[str] = []

    def prober():
        hdrs = solo.local_headers()
        i = 0
        while not stop_probe.is_set():
            t0 = time.monotonic()
            try:
                if i % 2 == 0:
                    r = call(solo.port, "GET", "/api/status")
                else:
                    r = call(solo.port, "GET", "/local/status", headers=hdrs)
                dt = (time.monotonic() - t0) * 1000.0
                if r is None or r[0] != 200:
                    probe_errors.append(f"bad response {r}")
                else:
                    latencies_ms.append(dt)
            except Exception as exc:
                probe_errors.append(repr(exc))
            i += 1
            time.sleep(0.025)

    t_probe = threading.Thread(target=prober, daemon=True)
    t_probe.start()
    try:
        # Must rapidly climb to the +120s ceiling (~height 121), pause cleanly, and advance >= 124
        assert wait_until(lambda: (solo.tip() or (0, ""))[0] >= 121, 15, 0.1), solo.tip()
        assert wait_until(lambda: (solo.tip() or (0, ""))[0] >= 124, 15, 0.1), solo.tip()

        # Submit a real signed tx from W0 -> W1 while solo is STILL actively mining at the ceiling!
        acc0 = solo.account(w0.addr.hex())
        bal0 = int(acc0["balance"])
        nonce0 = int(acc0["nonce"])
        assert bal0 > 2_000_000, acc0
        send_amt = 1_000_000
        tx = w0.send(p, w1.addr, send_amt, p.MIN_FEE, nonce=nonce0)
        res = solo.post_tx(tx)
        assert res.get("ok") is True and res.get("status") == "accepted", res

        # Wait for confirmation on BOTH solo and seed while still mining at the horizon
        assert wait_until(lambda: int(solo.account(w1.addr.hex())["balance"]) == send_amt, 20, 0.2), solo.account(w1.addr.hex())
        assert wait_until(lambda: int(seed.account(w1.addr.hex())["balance"]) == send_amt, 20, 0.2), seed.account(w1.addr.hex())
    finally:
        stop_probe.set()
        t_probe.join(timeout=5)

    # Stop solo mining and verify full convergence
    solo.set_mining(False, 0, w0.addr.hex())
    assert wait_until(lambda: solo.tip() == seed.tip(), 20, 0.1), (solo.tip(), seed.tip())
    assert solo.state_root() == seed.state_root()

    assert not probe_errors, f"API probe errors during ceiling burst: {probe_errors[:5]}"
    assert len(latencies_ms) >= 60, f"too few probes: {len(latencies_ms)}"
    latencies_ms.sort()
    p50 = latencies_ms[len(latencies_ms) // 2]
    p99 = latencies_ms[int(len(latencies_ms) * 0.99)]
    worst = latencies_ms[-1]
    print(f"[A1] height={solo.tip()[0]} probes={len(latencies_ms)} p50={p50:.1f}ms p99={p99:.1f}ms max={worst:.1f}ms")
    assert p99 < 250.0, f"API p99 degraded during future_limit burst: p99={p99:.1f}ms max={worst:.1f}ms"

    _assert_no_own_block_errors(solo)
    _assert_no_own_block_errors(seed)
    err_lines = [ln for ln in solo.read_log().splitlines() if " ERROR " in ln]
    assert not err_lines, f"solo logged ERRORs: {err_lines[:5]}"


# ============================================================================
# A2: Horizon-hugging malicious peer (+120s), rapid deeper reorgs & P2P spam
# ============================================================================
def test_A2_horizon_peer_reorgs_and_p2p_garbage_flood(cluster):
    # --- Part 1: exact +120s horizon peer block + future held/too_far spam + 60 garbage payloads ---
    now = int(time.time())
    genesis = now - 600
    tp1 = {"START_TARGET": MAX >> 11, "POW_LIMIT": MAX >> 4}
    p1 = get_params(NET, genesis_time=genesis, **tp1)
    w0 = gchain.Wallet.from_int(7101)
    w_att = gchain.Wallet.from_int(7102)

    relay1 = cluster.add(RustNode(GOOSE_BIN, cluster.base_dir, "a2-relay1", genesis_time=genesis, tp=tp1, alone=True)).start()
    victim1 = cluster.add(
        RustNode(GOOSE_BIN, cluster.base_dir, "a2-victim1", genesis_time=genesis, tp=tp1, peers=(relay1.url,))
    ).start()

    c = gchain.Chain(p1)
    base_blocks = []
    for i in range(5):
        t = genesis + 60 * (i + 1)
        base_blocks.append(c.extend(w_att.addr, split=[(w_att.addr, 1)], time=t))
    for b in base_blocks:
        assert relay1.post_block(b, source="127.0.0.9") == "accepted"
    assert wait_until(lambda: (victim1.tip() or (0, ""))[0] == 5, 15, 0.1), victim1.tip()

    # Craft a legal block #6 stamped at exact now + 120 (future_limit ceiling) and deliver to victim
    horizon_t = int(time.time()) + 120
    blk_horizon = c.extend(w_att.addr, split=[(w_att.addr, 1)], time=horizon_t)
    st = victim1.post_block(blk_horizon, source="127.0.0.10")
    assert st == "accepted", f"horizon block at now+120 rejected: {st}"
    assert wait_until(lambda: (victim1.tip() or (0, ""))[0] == 6, 10, 0.05), victim1.tip()

    # Enable solo mining right at the +120s horizon while blasting hostile P2P traffic from other IPs
    victim1.set_mining(True, 2, w0.addr.hex())

    # Craft valid-PoW future-held (+5000s) and too_far (+20000s) peer spam blocks on top of blk_horizon
    c_held = gchain.Chain(p1)
    for b in base_blocks + [blk_horizon]:
        c_held.accept(b)
    held_spam = c_held.extend(w_att.addr, split=[(w_att.addr, 1)], time=horizon_t + 4800, extranonce=11)
    c_far = gchain.Chain(p1)
    for b in base_blocks + [blk_horizon]:
        c_far.accept(b)
    far_spam = c_far.extend(w_att.addr, split=[(w_att.addr, 1)], time=horizon_t + 20000, extranonce=22)

    # Blast 100 hostile requests across multiple loopback attacker IPs (avoiding early single-IP ban)
    bad_payloads = [
        {"block": held_spam.hex()},
        {"block": far_spam.hex()},
        {"block": base_blocks[0].hex()},                      # duplicate old block
        {"block": "deadbeef"},                                # truncated header
        {"block": "zz" * 200},                                # invalid hex
        {"block": (bytes([blk_horizon[0] ^ 0xff]) + blk_horizon[1:]).hex()},  # corrupted header/PoW
    ]
    for i in range(100):
        src = f"127.0.0.{20 + (i % 20)}"
        if i % 10 == 9:
            call(victim1.port, "POST", "/p2p/block", raw_body=b"{not json", source=src)
        else:
            call(victim1.port, "POST", "/p2p/block", bad_payloads[i % len(bad_payloads)], source=src)

    # Victim must remain responsive, have 0 own-block errors, and resume mining past height 6
    t0 = time.monotonic()
    s_now = victim1.status()
    dt_ms = (time.monotonic() - t0) * 1000.0
    assert s_now is not None and dt_ms < 250.0, (s_now, dt_ms)
    assert wait_until(lambda: (victim1.tip() or (0, ""))[0] >= 8, 15, 0.1), victim1.tip()
    victim1.set_mining(False, 0, w0.addr.hex())
    assert wait_until(lambda: victim1.tip() == relay1.tip(), 20, 0.1), (victim1.tip(), relay1.tip())
    assert victim1.state_root() == relay1.state_root()
    _assert_no_own_block_errors(victim1)
    print(f"[A2 part1] survived +120s peer block + 100 hostile P2P blasts; tip={victim1.tip()[0]} api={dt_ms:.1f}ms")

    # --- Part 2: real Rust-mined competing deeper reorgs while victim is actively solo-mining ---
    now2 = int(time.time())
    genesis2 = now2 - 120
    tp2 = {"START_TARGET": MAX >> 20, "POW_LIMIT": MAX >> 4}
    relay2 = cluster.add(RustNode(GOOSE_BIN, cluster.base_dir, "a2-relay2", genesis_time=genesis2, tp=tp2, alone=True)).start()
    attacker = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a2-attacker",
            genesis_time=genesis2,
            tp=tp2,
            alone=True,
            extra=("--mine", w_att.addr.hex(), "--threads", "3"),
        )
    ).start()
    # Let disconnected attacker build a 6-block private branch first (deterministic heavier work)
    assert wait_until(lambda: (attacker.tip() or (0, ""))[0] >= 6, 45, 0.2), attacker.tip()
    attacker.set_mining(False, 0, w_att.addr.hex())
    att_h, att_tip = attacker.tip()
    att_blocks = [bytes.fromhex(attacker.block_at(h)["block"]) for h in range(1, att_h + 1)]
    att_headers = [b[: codec.HEADER_LEN] for b in att_blocks]

    # Now start victim2 actively solo-mining its own shorter chain (height >= 2, < att_h)
    victim2 = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a2-victim2",
            genesis_time=genesis2,
            tp=tp2,
            peers=(relay2.url,),
            extra=("--mine", w0.addr.hex(), "--threads", "1"),
        )
    ).start()
    assert wait_until(lambda: (victim2.tip() or (0, ""))[0] >= 2, 30, 0.1), victim2.tip()
    vic_h_before, vic_tip_before = victim2.tip()
    assert vic_h_before < att_h and att_tip != vic_tip_before, (vic_h_before, att_h)

    # Lone low-work height-1 fork block without its heavier header run must be dropped (anti-DoS)
    lone_st = victim2.post_block(att_blocks[0], source="127.0.0.14")
    assert lone_st == "dropped", f"expected low-work lone side block to be dropped, got {lone_st}"

    # Announce the heavier header chain first (as real P2P sync does), then push its bodies
    h_res = victim2.post_headers(att_headers, source="127.0.0.15")
    assert isinstance(h_res, dict) and h_res.get("ok") is True, f"post_headers failed: {h_res}"
    for h_idx, raw in enumerate(att_blocks, start=1):
        b_st = victim2.post_block(raw, source="127.0.0.15")
        assert b_st == "accepted", f"attacker fork block {h_idx}/{att_h} rejected: {b_st}"

    # Victim must reorg onto attacker's tip and immediately mine past it (att_h + 1)
    assert wait_until(lambda: (victim2.tip() or (0, ""))[0] >= att_h + 1, 25, 0.1), (victim2.tip(), att_h)
    victim2.set_mining(False, 0, w0.addr.hex())
    assert wait_until(lambda: victim2.tip() == relay2.tip(), 20, 0.1), (victim2.tip(), relay2.tip())
    assert victim2.state_root() == relay2.state_root()
    # Verify attacker's tip is now an ancestor on victim2's canonical chain
    assert victim2.block_at(att_h)["id"] == att_tip, "victim did not reorg onto heavier attacker branch"
    assert f"solo job " in victim2.read_log()
    _assert_no_own_block_errors(victim2)
    print(f"[A2 part2] reorged victim {vic_h_before}->{att_h}->{victim2.tip()[0]} cleanly; state roots match")


# ============================================================================
# A3: Wall-clock rollback past future_limit (120s) and future_keep (7200s)
# ============================================================================
def test_A3_wall_clock_rollback_past_future_limit_and_future_keep(cluster):
    now = int(time.time())
    genesis = now - 200
    tp = {"START_TARGET": MAX >> 7, "POW_LIMIT": MAX >> 4}
    w0 = gchain.Wallet.from_int(7201)

    # Phase 1: mine >= 15 blocks at normal clock
    n1 = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a3-solo",
            genesis_time=genesis,
            tp=tp,
            alone=True,
            clock_offset=0,
            extra=("--mine", w0.addr.hex(), "--threads", "2"),
            log_suffix="-p1",
        )
    ).start()
    assert wait_until(lambda: (n1.tip() or (0, ""))[0] >= 15, 15, 0.1), n1.tip()
    rc1 = n1.stop()
    assert rc1 == 0, f"phase1 stop rc={rc1}"
    _assert_no_own_block_errors(n1)

    # Phase 2: roll wall clock back -300s (> future_limit=120, < future_keep=7200) on SAME data dir
    n2 = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a3-solo",
            genesis_time=genesis,
            tp=tp,
            alone=True,
            clock_offset=-300,
            extra=("--mine", w0.addr.hex(), "--threads", "2"),
            log_suffix="-p2-rb300",
        )
    ).start()
    h_base = n2.tip()[0]
    for _ in range(15):
        t0 = time.monotonic()
        t = n2.tip()
        dt_ms = (time.monotonic() - t0) * 1000.0
        assert t is not None and t[0] == h_base, f"height moved illegally during -300s rollback: {t} vs {h_base}"
        assert dt_ms < 200.0, f"slow API during -300s rollback: {dt_ms:.1f}ms"
        time.sleep(0.2)
    rc2 = n2.stop()
    assert rc2 == 0, f"phase2 stop rc={rc2}"
    _assert_no_own_block_errors(n2)
    assert " ERROR " not in n2.read_log(), n2.read_log()[-2000:]

    # Phase 3: roll wall clock back -8000s (> future_keep=7200!) on SAME data dir
    n3 = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a3-solo",
            genesis_time=genesis,
            tp=tp,
            alone=True,
            clock_offset=-8000,
            extra=("--mine", w0.addr.hex(), "--threads", "2"),
            log_suffix="-p3-rb8000",
        )
    ).start()
    assert n3.tip()[0] == h_base
    for _ in range(15):
        t0 = time.monotonic()
        t = n3.tip()
        dt_ms = (time.monotonic() - t0) * 1000.0
        assert t is not None and t[0] == h_base, f"height moved illegally during -8000s rollback: {t} vs {h_base}"
        assert dt_ms < 200.0, f"slow API during -8000s rollback: {dt_ms:.1f}ms"
        time.sleep(0.2)
    rc3 = n3.stop()
    assert rc3 == 0, f"phase3 stop rc={rc3}"
    _assert_no_own_block_errors(n3)
    assert "too_far" not in n3.read_log() and " ERROR " not in n3.read_log(), n3.read_log()[-2000:]

    # Phase 4: advance clock forward (+200s) and verify solo mining resumes cleanly
    n4 = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a3-solo",
            genesis_time=genesis,
            tp=tp,
            alone=True,
            clock_offset=200,
            extra=("--mine", w0.addr.hex(), "--threads", "2"),
            log_suffix="-p4-recover",
        )
    ).start()
    assert wait_until(lambda: (n4.tip() or (0, ""))[0] >= h_base + 5, 15, 0.1), (n4.tip(), h_base)
    rc4 = n4.stop()
    assert rc4 == 0, f"phase4 stop rc={rc4}"
    _assert_no_own_block_errors(n4)
    print(f"[A3] rollback -300s & -8000s cleanly held at h={h_base} with 0 errors; recovered to h>={h_base + 5}")


# ============================================================================
# A4: Pool-member & relay-node isolation under active share/block burst
# ============================================================================
def test_A4_pool_member_and_relay_isolation_under_burst(cluster):
    now = int(time.time())
    genesis = now - 60
    tp = {"START_TARGET": MAX >> 19, "POW_LIMIT": MAX >> 4, "BLOCK_TIME": 4}
    p = get_params(NET, genesis_time=genesis, **tp)
    pool_name = "advpool.test"
    op_w = gchain.Wallet.from_int(7300)
    mem_w = gchain.Wallet.from_int(7301)
    solo_w = gchain.Wallet.from_int(7302)

    seed = cluster.add(RustNode(GOOSE_BIN, cluster.base_dir, "a4-seed", genesis_time=genesis, tp=tp, alone=True)).start()
    pool = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a4-pool",
            genesis_time=genesis,
            tp=tp,
            peers=(seed.url,),
            extra=("--pool-name", pool_name, "--pool-operator", op_w.addr.hex()),
        )
    ).start()

    exp = now + 3600
    sig = _sign_pool(p, mem_w, exp, pool_name)
    signin_file = cluster.base_dir / "member-signin.json"
    signin_file.write_text(
        json.dumps({"addr": mem_w.addr.hex(), "pk": mem_w.pk.hex(), "expiry": str(exp), "sig": sig.hex()})
    )

    member = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a4-member",
            genesis_time=genesis,
            tp=tp,
            public=False,
            peers=(pool.url,),
            extra=("--join-pool", pool.url, "--signin", str(signin_file), "--threads", "2"),
        )
    ).start()
    solo = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a4-solo",
            genesis_time=genesis,
            tp=tp,
            public=False,
            peers=(seed.url,),
            extra=("--mine", solo_w.addr.hex(), "--threads", "2"),
        )
    ).start()

    def both_found():
        ps = pool.local_status()
        ss = solo.local_status()
        if not ps or not ss:
            return False
        p_blocks = (ps.get("pool_mode") or {}).get("blocks_found", 0)
        s_blocks = (ss.get("solo") or {}).get("blocks", 0)
        return p_blocks >= 2 and s_blocks >= 2

    assert wait_until(both_found, 90, 0.3), (pool.local_status(), solo.local_status())
    pool_blocks = pool.local_status()["pool_mode"]["blocks_found"]
    solo_blocks = solo.local_status()["solo"]["blocks"]

    member.set_mining(False, 0, mem_w.addr.hex())
    solo.set_mining(False, 0, solo_w.addr.hex())
    everyone = [seed, pool, member, solo]
    if not wait_until(lambda: len({n.tip() for n in everyone}) == 1, 15, 0.2):
        # Consensus rule B-1 (rec.work > tip.work) keeps first-seen on an equal-work height tie
        # when both miners stop at the exact same height. Mine 1 tie-breaker block on solo so
        # one branch has strictly higher work and all 4 nodes converge deterministically.
        tie_h = max(n.tip()[0] for n in everyone)
        solo.set_mining(True, 2, solo_w.addr.hex())
        assert wait_until(lambda: solo.tip()[0] > tie_h, 30, 0.2), [n.tip() for n in everyone]
        solo.set_mining(False, 0, solo_w.addr.hex())
    assert wait_until(lambda: len({n.tip() for n in everyone}) == 1, 30, 0.2), [n.tip() for n in everyone]
    assert len({n.state_root() for n in everyone}) == 1

    # Isolation checks: only solo ever enters SoloMining::new_job ("solo job ")
    assert "solo job " in solo.read_log(), "expected debug solo job lines in solo log"
    for non_solo in (seed, pool, member):
        assert "solo job " not in non_solo.read_log(), f"non-solo node {non_solo.name} entered SoloMining!"
        _assert_no_own_block_errors(non_solo)
    _assert_no_own_block_errors(solo)
    print(
        f"[A4] converged h={seed.tip()[0]} "
        f"pool_blocks={pool_blocks} "
        f"solo_blocks={solo_blocks} (0 solo jobs on seed/pool/member)"
    )


# ============================================================================
# A5: Rapid /local/mining thrash + 5x mid-burst SIGTERM clean shutdown cycles
# ============================================================================
def test_A5_mining_reconfig_thrash_and_midburst_sigterm(cluster):
    now = int(time.time())
    genesis = now - 120
    tp = {"START_TARGET": MAX >> 7, "POW_LIMIT": MAX >> 4}
    w0 = gchain.Wallet.from_int(7401)
    w1 = gchain.Wallet.from_int(7402)

    seed = cluster.add(RustNode(GOOSE_BIN, cluster.base_dir, "a5-seed", genesis_time=genesis, tp=tp, alone=True)).start()
    victim = cluster.add(
        RustNode(GOOSE_BIN, cluster.base_dir, "a5-victim", genesis_time=genesis, tp=tp, peers=(seed.url,), log_suffix="-thrash")
    ).start()

    # 40 rapid toggles while blocks are actively bursting
    configs = [
        (True, 2, w0.addr.hex()),
        (True, 4, w0.addr.hex()),
        (False, 0, w0.addr.hex()),
        (True, 1, w1.addr.hex()),
        (True, 3, w1.addr.hex()),
        (False, 0, w1.addr.hex()),
    ]
    for i in range(40):
        on, thr, addr = configs[i % len(configs)]
        victim.set_mining(on, thr, addr)
        time.sleep(0.04)

    rc = victim.stop()
    assert rc == 0 and "node stopped" in victim.read_log(), (rc, victim.read_log()[-1000:])
    _assert_no_own_block_errors(victim)

    # 5 consecutive mid-burst SIGTERM shutdown & reopen cycles on the SAME data folder
    for cycle in range(1, 6):
        v = cluster.add(
            RustNode(
                GOOSE_BIN,
                cluster.base_dir,
                "a5-victim",
                genesis_time=genesis,
                tp=tp,
                peers=(seed.url,),
                extra=("--mine", w0.addr.hex(), "--threads", "2"),
                log_suffix=f"-sigterm{cycle}",
            )
        ).start()
        time.sleep(0.6)
        rc = v.stop(sig=signal.SIGTERM, timeout=10.0)
        assert rc == 0, f"cycle {cycle} did not exit cleanly on SIGTERM: rc={rc}"
        assert "node stopped" in v.read_log(), f"cycle {cycle} missing 'node stopped'"
        _assert_no_own_block_errors(v)

    # Final clean reopen and state-root convergence check against seed
    v_final = cluster.add(
        RustNode(GOOSE_BIN, cluster.base_dir, "a5-victim", genesis_time=genesis, tp=tp, peers=(seed.url,), log_suffix="-final")
    ).start()
    assert wait_until(lambda: v_final.tip() == seed.tip() and (v_final.tip() or (0, ""))[0] >= 20, 20, 0.1), (
        v_final.tip(),
        seed.tip(),
    )
    assert v_final.state_root() == seed.state_root()
    _assert_no_own_block_errors(v_final)
    print(f"[A5] 40 reconfigs + 5 mid-burst SIGTERMs exited 0 cleanly; converged h={v_final.tip()[0]}")


# ============================================================================
# A6: Optional live-canary block-text header + Option C+ verification
# ============================================================================
def test_A6_canary_block_text_header_and_fast_mine(cluster):
    if not CANARY_BIN or not os.access(CANARY_BIN, os.X_OK):
        pytest.skip("GOOSENODE_CANARY_BIN not provided")
    now = int(time.time())
    genesis = now - 120
    tp = {"START_TARGET": MAX >> 7, "POW_LIMIT": MAX >> 4}
    w0 = gchain.Wallet.from_int(7501)

    # 1. Invalid GOOSE_BLOCK_TEXT (>12 bytes) must fail fast at start
    bad_node = RustNode(
        CANARY_BIN,
        cluster.base_dir,
        "a6-badtext",
        genesis_time=genesis,
        tp=tp,
        alone=True,
        extra=("--mine", w0.addr.hex(), "--threads", "1"),
        env_extra={"GOOSE_BLOCK_TEXT": "1234567890123"},
    )
    rc_bad = bad_node.start(wait=10, expect_fail=True)
    assert rc_bad != 0 and "GOOSE_BLOCK_TEXT" in bad_node.read_log(), (rc_bad, bad_node.read_log())

    # 2. Valid GOOSE_BLOCK_TEXT mines cleanly past future_limit ceiling with exact header bytes
    tag = "ADV-CANARY1"
    canary = cluster.add(
        RustNode(
            CANARY_BIN,
            cluster.base_dir,
            "a6-canary",
            genesis_time=genesis,
            tp=tp,
            alone=True,
            extra=("--mine", w0.addr.hex(), "--threads", "2"),
            env_extra={"GOOSE_BLOCK_TEXT": tag},
        )
    ).start()
    assert wait_until(lambda: (canary.tip() or (0, ""))[0] >= 122, 15, 0.1), canary.tip()
    h_done = canary.tip()[0]
    blk1 = canary.block_at(1)
    hdr1 = codec.decode_header(bytes.fromhex(blk1["header"]))
    embedded = struct.pack("<QI", hdr1.extranonce, hdr1.nonce & 0xFFFF_FFFF)
    assert embedded == b"ADV-CANARY1 ", f"unexpected header block text: {embedded!r}"
    rc = canary.stop()
    assert rc == 0 and "node stopped" in canary.read_log()
    _assert_no_own_block_errors(canary)
    print(f"[A6 canary] GOOSE_BLOCK_TEXT={embedded!r} verified on h=1..{h_done} with 0 held errors")


# ============================================================================
# A7: Real GET /p2p/peers seed discovery + SIGKILL seed outage resilience
# ============================================================================
def test_A7_seed_discovery_and_seed_death_propagation(cluster):
    """Four public nodes on distinct loopback IPs (127.0.0.1..4) with discovery ON:
      - relay_b (127.0.0.2) and relay_d (127.0.0.4 -> relay_b) form the peer network
      - seed (127.0.0.1) knows relay_b and relay_d
      - solo_c (127.0.0.3, NOT --alone) starts knowing ONLY seed
    Verify:
      1. seed serves relay_b and relay_d via GET /p2p/peers.
      2. solo_c discovers and connects to relay_b / relay_d automatically through seed.
      3. After SIGKILLing seed completely, solo_c stays ready (no --alone!), mines >= 5 blocks
         that propagate across the discovered mesh to BOTH relay_b and relay_d, and mines a live
         signed transaction submitted at the far node relay_d into a block confirmed everywhere.
    """
    now = int(time.time())
    genesis = now - 120
    tp = {"START_TARGET": MAX >> 19, "POW_LIMIT": MAX >> 4}
    p = get_params(NET, genesis_time=genesis, **tp)
    w0 = gchain.Wallet.from_int(7601)
    w1 = gchain.Wallet.from_int(7602)

    relay_b = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a7-relay-b",
            host="127.0.0.2",
            genesis_time=genesis,
            tp=tp,
            alone=True,
            discovery=True,
        )
    ).start()
    relay_d = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a7-relay-d",
            host="127.0.0.4",
            genesis_time=genesis,
            tp=tp,
            peers=(relay_b.url,),
            discovery=True,
        )
    ).start()
    seed = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a7-seed",
            host="127.0.0.1",
            genesis_time=genesis,
            tp=tp,
            peers=(relay_b.url, relay_d.url),
            discovery=True,
        )
    ).start()

    # Wait until seed has reached both relay_b and relay_d and advertises them on /p2p/peers
    assert wait_until(
        lambda: {relay_b.url, relay_d.url}.issubset(set(seed.p2p_peers())),
        20,
        0.2,
    ), seed.p2p_peers()

    # Start solo_c knowing ONLY seed (no --alone, no --peer for relay_b or relay_d!)
    solo_c = cluster.add(
        RustNode(
            GOOSE_BIN,
            cluster.base_dir,
            "a7-solo-c",
            host="127.0.0.3",
            genesis_time=genesis,
            tp=tp,
            peers=(seed.url,),
            discovery=True,
        )
    ).start()

    def solo_discovered_mesh():
        ls = solo_c.local_status()
        if not ls:
            return False
        ok_addrs = {
            peer["address"]
            for peer in ls.get("peers", [])
            if isinstance(peer, dict) and peer.get("ok") is True
        }
        return bool(ok_addrs & {relay_b.url, relay_d.url})

    assert wait_until(solo_discovered_mesh, 30, 0.2), solo_c.local_status()
    discovered = sorted(
        peer["address"]
        for peer in solo_c.local_status().get("peers", [])
        if peer.get("ok") and peer.get("address") != seed.url
    )

    # Kill seed abruptly (SIGKILL): solo_c must survive using ONLY its discovered peers!
    seed.kill()

    # Start solo mining on solo_c AFTER seed is dead
    solo_c.set_mining(True, 2, w0.addr.hex())
    assert wait_until(
        lambda: (solo_c.tip() or (0, ""))[0] >= 5
        and (relay_b.tip() or (0, ""))[0] >= 5
        and (relay_d.tip() or (0, ""))[0] >= 5,
        45,
        0.2,
    ), (solo_c.tip(), relay_b.tip(), relay_d.tip())

    # Submit a live signed transaction to the far node relay_d; it must propagate over the
    # seedless mesh to solo_c, get mined, and confirm on all 3 surviving nodes!
    acc0 = relay_d.account(w0.addr.hex())
    bal0 = int(acc0["balance"])
    nonce0 = int(acc0["nonce"])
    assert bal0 > 2_000_000, acc0
    send_amt = 1_000_000
    tx = w0.send(p, w1.addr, send_amt, p.MIN_FEE, nonce=nonce0)
    tx_res = relay_d.post_tx(tx)
    assert tx_res.get("ok") is True and tx_res.get("status") == "accepted", tx_res

    survivors = [solo_c, relay_b, relay_d]
    assert wait_until(
        lambda: all(int(n.account(w1.addr.hex())["balance"]) == send_amt for n in survivors),
        45,
        0.2,
    ), [n.account(w1.addr.hex()) for n in survivors]

    # Stop mining and confirm identical tip, state root, and zero errors/non-solo wakes
    solo_c.set_mining(False, 0, w0.addr.hex())
    assert wait_until(lambda: len({n.tip() for n in survivors}) == 1, 25, 0.2), [n.tip() for n in survivors]
    assert len({n.state_root() for n in survivors}) == 1
    assert "solo job " in solo_c.read_log()
    for rel in (relay_b, relay_d):
        assert "solo job " not in rel.read_log(), f"relay {rel.name} unexpectedly ran SoloMining!"
        _assert_no_own_block_errors(rel)
    _assert_no_own_block_errors(solo_c)
    print(
        f"[A7 seed-discovery+outage] solo_c discovered {discovered} via seed; after SIGKILL(seed), "
        f"mined+relayed blocks & far-node tx cleanly to h={solo_c.tip()[0]} (3/3 state roots match)"
    )
