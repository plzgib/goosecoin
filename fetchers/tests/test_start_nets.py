"""fetchers/deploy/start.py accepts the mainnet networks the way the seeds' start script does, and refuses
what it must: goosecoin-main until the build has its first time, and an unknown network."""
import json
import os
import signal
import socket
import subprocess
import sys

import pytest

START = os.path.join(os.path.dirname(__file__), "..", "deploy", "start.py")


def run(**env):
    e = {k: v for k, v in os.environ.items() if k not in ("NET_ID", "GENESIS_TIME", "FETCHER_SECRET_HEX")}
    e.update(POSITION="0", NODE_URL="http://127.0.0.1:1", **env)
    return subprocess.run([sys.executable, START], env=e, capture_output=True, text=True, timeout=30)


def test_mainnet_refuses_to_start_without_its_first_time():
    from goose3 import params as P
    if P.MAIN_GENESIS_TIME is not None:
        pytest.skip("the build is pinned: the refusal no longer applies")
    r = run(NET_ID="goosecoin-main", FETCHER_SECRET_HEX="02" * 32)
    assert r.returncode != 0
    assert "launch pin" in r.stderr
    assert "02" * 32 not in r.stderr + r.stdout


def test_unknown_network_is_refused_and_names_the_mainnet_nets():
    r = run(NET_ID="goosecoin-nope")
    assert r.returncode != 0
    assert "goosecoin-main-rehearsal" in r.stderr


def free_port():
    with socket.socket() as k:
        k.bind(("127.0.0.1", 0))
        return k.getsockname()[1]


def start_rehearsal(tmp_path, **extra):
    """Start the fetcher on the main rehearsal in its own process group; return (process, config path)."""
    p = subprocess.Popen([sys.executable, START], env=dict(
        os.environ, NET_ID="goosecoin-main-rehearsal", POSITION="1", NODE_URL="http://127.0.0.1:1",
        DATA_DIR=str(tmp_path), BRIDGE_PORT=str(free_port()), PORT=str(free_port()), **extra),
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    return p, tmp_path / "a" / "conf.json"


def read_conf(p, conf):
    import time
    try:
        for _ in range(50):
            if conf.exists() and conf.stat().st_size:
                time.sleep(0.2)
                return json.loads(conf.read_text())
            time.sleep(0.2)
        raise AssertionError("no config written")
    finally:
        os.killpg(p.pid, signal.SIGKILL)   # the bridge and the fetcher too, not only start.py
        p.wait()


def test_main_rehearsal_takes_its_own_first_time(tmp_path):
    d = read_conf(*start_rehearsal(tmp_path, GENESIS_TIME="1796704627"))
    assert d["net"] == "goosecoin-main-rehearsal" and d["genesis_time"] == 1796704627 and d["position"] == 1


def test_main_rehearsal_without_a_time_uses_the_built_in_one(tmp_path):
    from goose3 import params as P
    d = read_conf(*start_rehearsal(tmp_path))
    assert d["genesis_time"] == P.MAIN_REHEARSAL_GENESIS_TIME
