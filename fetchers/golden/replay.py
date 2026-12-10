"""Replay of one science fetcher (a, b or c) on a fixed Kessler export, and what it signs.

Three instances of the fetcher run against the test node and the Kessler stand-in of fetchers/testnet, on the
goosecoin-3-test network with its public test oracle keys. The Kessler files are the recorded ones in
fetchers/golden/inputs, the wallets and their requests are fixed, and the export time is fixed, so the snapshot
the fetchers sign is the same bytes on every run. Signing is deterministic (goose3.crypto.sign, rnd = zero).

A small relay stands between the fetchers and the node and keeps every snapshot a fetcher hands over, as the
exact bytes it sent. Only one thing may differ from run to run: which two or three oracles' signatures got in
first (the `signers` byte and the signatures after it); the core and each signature never change.

    python3 -m fetchers.golden.replay a --write     # makes fetchers/golden/expected/a.json (from main only)
"""
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from http.server import ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
for _p in (ROOT, os.path.join(ROOT, "chain3"), os.path.join(ROOT, "fetchers", "testnet")):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from common import JsonHandler  # noqa: E402  (fetchers/testnet/common.py)
from goose3 import crypto, get_params  # noqa: E402
from goose3.chain import Wallet  # noqa: E402
from goose3.codec import _Reader, _frame_snapshot  # noqa: E402
from goose3.params import ORACLE_SECRETS  # noqa: E402
from goose3.records import sign_request  # noqa: E402

GENESIS = 1800000000
EXPORT = GENESIS + 2100          # the fixed export time (a block of the test chain is mined at this time)
SCALE = 60.0
OVERRIDES = {"REBIND_BLOCKS": 240}
IMPLS = ("a", "b", "c")
TEST_USERS = [701, 702, 703, 704, 705]
TEST_WALLETS = [2001, 2002, 2003, 2004, 2005]
TEST_TEAMS = [79, 79, 5, 0, 79]       # team 0: no team; user 705 names no code and must not be confirmed
BYSTANDER = 799


def inputs_path(name):
    return os.path.join(HERE, "inputs", name)


def expected_path(impl):
    return os.path.join(HERE, "expected", impl + ".json")


def free_ports(n):
    socks = [socket.socket() for _ in range(n)]
    try:
        for s in socks:
            s.bind(("127.0.0.1", 0))
        return [s.getsockname()[1] for s in socks]
    finally:
        for s in socks:
            s.close()


def call(url, obj=None, headers=None, timeout=30):
    req = urllib.request.Request(url, data=None if obj is None else json.dumps(obj).encode(),
                                 headers=dict(headers or {}, **({"Content-Type": "application/json"} if obj is not None else {})),
                                 method="GET" if obj is None else "POST")
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read())


class Tap:
    """Between the fetchers and the node: passes every request on and keeps the body of each POST /snapshot."""

    def __init__(self, node_url, port):
        self.snapshots = []
        tap = self

        class H(JsonHandler):
            def _pass(self):
                body = self._body() if self.command == "POST" else None
                if self.command == "POST" and self.path.split("?")[0] == "/snapshot":
                    tap.snapshots.append(body)
                req = urllib.request.Request(node_url + self.path, data=body, method=self.command,
                                             headers={k: v for k, v in self.headers.items()
                                                      if k.lower() in ("content-type", "x-goose-from")})
                try:
                    with urllib.request.urlopen(req, timeout=30) as r:
                        code, out, ctype = r.status, r.read(), r.headers.get("Content-Type", "application/json")
                except urllib.error.HTTPError as e:
                    code, out, ctype = e.code, e.read(), e.headers.get("Content-Type", "application/json")
                except OSError:           # the node is gone (the run is over)
                    code, out, ctype = 502, b"{}", "application/json"
                self._send(code, out, ctype)

            do_GET = do_POST = do_HEAD = _pass

        ThreadingHTTPServer.allow_reuse_address = True
        self.srv = ThreadingHTTPServer(("127.0.0.1", port), H)
        self.srv.daemon_threads = True
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()

    def close(self):
        self.srv.shutdown()
        self.srv.server_close()


def snapshot_bytes(hex_or_json):
    """The snapshot bytes of a POST /snapshot body (the test node takes raw bytes or {"hex": ...})."""
    try:
        return bytes.fromhex(json.loads(hex_or_json)["hex"])
    except Exception:
        return bytes(hex_or_json)


def split_snapshot(raw):
    """(core, signers byte, {position: signature}) of snapshot bytes."""
    sn = _frame_snapshot(_Reader(raw))
    core = sn.core
    assert raw[:len(core)] == core and raw[len(core)] == sn.signers
    return core, sn.signers, dict(zip(sn.signer_positions(), sn.sigs))


def users_for_replay():
    """The recorded Kessler user file (the anonymised real one plus six test accounts, see make_inputs.py)."""
    xml = open(inputs_path("kessler-users.xml"), encoding="utf-8").read()
    return xml


def run(impl, timeout=90):
    """Run fetcher `impl` three times over the fixed export; return the raw snapshots handed to the node."""
    assert impl in IMPLS
    work = tempfile.mkdtemp(prefix="golden-%s-" % impl)
    node_p, kess_p, tap_p, *base_ports = free_ports(6)
    r0 = time.time()
    clock = {"v0": GENESIS + 300, "r0": r0, "scale": SCALE, "skew": 0.0}
    params = get_params("goosecoin-3-test", genesis_time=GENESIS, **OVERRIDES)
    pks = sorted(crypto.wallet_keys(s)[0] for s in ORACLE_SECRETS)
    secret_at = {pks.index(crypto.wallet_keys(s)[0]): s for s in ORACLE_SECRETS}
    procs, tap = [], None

    def spawn(args, conf, name):
        path = os.path.join(work, name + ".json")
        json.dump(conf, open(path, "w"))
        log = open(os.path.join(work, name + ".out"), "w")
        procs.append(subprocess.Popen([sys.executable] + args + [path], cwd=ROOT, stdout=log, stderr=subprocess.STDOUT))

    try:
        node = "http://127.0.0.1:%d" % node_p
        kess = "http://127.0.0.1:%d" % kess_p
        spawn(["fetchers/testnet/node.py"], {"listen": "127.0.0.1:%d" % node_p, "net": "goosecoin-3-test",
              "genesis_time": GENESIS, "params_overrides": OVERRIDES, "clock": clock,
              "log": os.path.join(work, "node.log")}, "node")
        spawn(["fetchers/testnet/kessler.py"], {"listen": "127.0.0.1:%d" % kess_p, "clock": clock}, "kessler")
        tap = Tap(node, tap_p)
        for i in range(3):
            conf = {"position": i, "trust_sender_header": True, "secret_hex": secret_at[i].hex(),
                    "listen": "127.0.0.1:%d" % base_ports[i],
                    "peers": {str(j): "http://127.0.0.1:%d" % base_ports[j] for j in range(3) if j != i},
                    "node": "http://127.0.0.1:%d" % tap_p, "view": "v%d" % i,
                    "kessler": kess, "data_dir": os.path.join(work, "f%d" % i),
                    "net": "goosecoin-3-test", "genesis_time": GENESIS, "params_overrides": OVERRIDES, "clock": clock}
            spawn(["-m", "fetchers." + impl], conf, "f%d" % i)
        _wait(lambda: call(node + "/tip", timeout=2)["time"] is not None, 30, "the test node")
        # the chain must show the export time, and six blocks more, before the files appear
        _wait(lambda: call(node + "/tip")["time"] >= EXPORT + 180, 120, "the chain at the export time")
        tip_h = call(node + "/tip")["height"]
        call(kess + "/ctl/publish", {"update_time": EXPORT, "tables_lm": EXPORT, "xml": users_for_replay(),
                                     "user_lm": EXPORT + 1})
        wallets = [Wallet.from_int(w) for w in TEST_WALLETS]
        deadline = time.time() + timeout
        sent = set()
        while time.time() < deadline and len(call(node + "/included")["included"]) == 0:
            tip_h = call(node + "/tip")["height"]
            for k, (uid, w) in enumerate(zip(TEST_USERS, wallets)):
                raw = sign_request(params, uid, w.addr, tip_h, w.pk, w.sk).encode().hex()
                for i in range(3):
                    if (k, i) in sent:
                        continue
                    try:
                        r = call("http://127.0.0.1:%d/submit" % base_ports[i], {"type": "request", "hex": raw},
                                 headers={"X-Goose-Sender": "10.0.0.%d" % (k + 1)}, timeout=10)
                    except Exception:
                        continue
                    if r.get("result") == "taken":
                        sent.add((k, i))
            time.sleep(1)
        included = call(node + "/included")["included"]
        if not included:
            raise AssertionError("the fetchers handed no snapshot to the chain; logs in %s" % work)
        time.sleep(2)           # a late third signature may still arrive
        snaps = [snapshot_bytes(b) for b in list(tap.snapshots)]
        return {"snapshots": snaps, "included": included, "work": work}
    finally:
        for pr in procs:
            pr.terminate()
        for pr in procs:
            try:
                pr.wait(5)
            except Exception:
                pr.kill()
        if tap:
            tap.close()


def cleanup(result):
    shutil.rmtree(result["work"], ignore_errors=True)


def _wait(fn, seconds, what):
    end = time.time() + seconds
    while time.time() < end:
        try:
            if fn():
                return
        except Exception:
            pass
        time.sleep(0.5)
    raise AssertionError("waited %d s for %s" % (seconds, what))


def summarize(result):
    """The core and the signatures of the snapshots the fetchers handed over."""
    cores, sigs = set(), {}
    for raw in result["snapshots"]:
        core, _, by_pos = split_snapshot(raw)
        cores.add(core)
        for pos, s in by_pos.items():
            sigs.setdefault(pos, set()).add(s)
    return cores, sigs


def oracle_signatures(params, core):
    """The signature of each oracle position over `core`: deterministic, so the same on every run."""
    pairs = sorted((crypto.wallet_keys(s), s) for s in ORACLE_SECRETS)
    return {pos: crypto.sign(keys[1], params.CHAIN_ID + core, params.CTX_SNAP) for pos, (keys, _) in enumerate(pairs)}


def main(argv):
    impl = argv[1]
    result = run(impl)
    cores, sigs = summarize(result)
    assert len(cores) == 1 and all(len(v) == 1 for v in sigs.values()), "not one core and one signature each"
    core = next(iter(cores))
    params = get_params("goosecoin-3-test", genesis_time=GENESIS, **OVERRIDES)
    want = oracle_signatures(params, core)
    assert all(next(iter(v)) == want[p] for p, v in sigs.items()), "a signature is not the oracle's own"
    out = {"impl": impl, "net": "goosecoin-3-test", "core": core.hex(),
           "signatures": {str(p): s.hex() for p, s in sorted(want.items())}}
    if "--write" in argv:
        os.makedirs(os.path.dirname(expected_path(impl)), exist_ok=True)
        json.dump(out, open(expected_path(impl), "w"), indent=1, sort_keys=True)
        print("wrote", expected_path(impl), "signers seen", sorted(sigs))
    else:
        print(json.dumps(out)[:300])
    cleanup(result)


if __name__ == "__main__":
    main(sys.argv)
