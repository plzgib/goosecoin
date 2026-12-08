"""fetchers/deploy/start.py accepts the mainnet networks the way the seeds' start script does, and refuses
what it must: goosecoin-main until the build has its first time, and an unknown network."""
import os
import subprocess
import sys

START = os.path.join(os.path.dirname(__file__), "..", "deploy", "start.py")


def run(**env):
    e = {k: v for k, v in os.environ.items() if k not in ("NET_ID", "GENESIS_TIME", "FETCHER_SECRET_HEX")}
    e.update(POSITION="0", NODE_URL="http://127.0.0.1:1", **env)
    return subprocess.run([sys.executable, START], env=e, capture_output=True, text=True, timeout=30)


def test_mainnet_refuses_to_start_without_its_first_time():
    from goose3 import params as P
    if P.MAIN_GENESIS_TIME is not None:
        return  # pinned: the refusal below no longer applies
    r = run(NET_ID="goosecoin-main", FETCHER_SECRET_HEX="02" * 32)
    assert r.returncode != 0
    assert "launch pin" in r.stderr
    assert "02" * 32 not in r.stderr + r.stdout


def test_unknown_network_is_refused_and_names_the_mainnet_nets():
    r = run(NET_ID="goosecoin-nope")
    assert r.returncode != 0
    assert "goosecoin-main-rehearsal" in r.stderr


def test_main_rehearsal_takes_its_own_first_time(tmp_path):
    p = subprocess.Popen([sys.executable, START], env=dict(
        os.environ, NET_ID="goosecoin-main-rehearsal", POSITION="1", GENESIS_TIME="1796704627",
        NODE_URL="http://127.0.0.1:1", DATA_DIR=str(tmp_path), BRIDGE_PORT="17299", PORT="17298"),
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        import json
        import time
        conf = tmp_path / "a" / "conf.json"
        for _ in range(50):
            if conf.exists():
                break
            time.sleep(0.2)
        d = json.loads(conf.read_text())
        assert d["net"] == "goosecoin-main-rehearsal" and d["genesis_time"] == 1796704627 and d["position"] == 1
    finally:
        p.kill()
        p.wait()
