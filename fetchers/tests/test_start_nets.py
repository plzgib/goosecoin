"""fetchers/deploy/start.py accepts the mainnet networks the way the seeds' start script does, and refuses
what it must: goosecoin-main until the build has its first time, and an unknown network."""
import json
import os
import signal
import socket
import subprocess
import sys
import time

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


def start_rehearsal(tmp_path, program=(START,), stderr=subprocess.DEVNULL, **extra):
    """Start the fetcher on the main rehearsal in its own process group; return (process, config path)."""
    p = subprocess.Popen([sys.executable, *program], env={**dict(
        os.environ, NET_ID="goosecoin-main-rehearsal", POSITION="1", NODE_URL="http://127.0.0.1:1",
        DATA_DIR=str(tmp_path), BRIDGE_PORT=str(free_port()), PORT=str(free_port())), **extra},
        stdout=subprocess.DEVNULL, stderr=stderr, start_new_session=True)
    return p, tmp_path / "a" / "conf.json"


def read_conf(p, conf):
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


@pytest.mark.parametrize("name", ["", "d", "A", "../a"])
def test_a_wrong_fetcher_name_is_refused(tmp_path, name):
    r = run(NET_ID="goosecoin-main-rehearsal", FETCHER=name, DATA_DIR=str(tmp_path / "data"))
    assert r.returncode != 0 and "FETCHER must be a, b or c" in r.stderr
    assert not (tmp_path / "data").exists()


def test_the_config_is_a_new_file_for_this_user_only(tmp_path):
    other, conf = tmp_path / "other", tmp_path / "a" / "conf.json"
    conf.parent.mkdir()
    for old in (lambda: conf.write_text("{}"), lambda: conf.symlink_to(other)):
        other.write_text("")
        other.chmod(0o644)
        conf.unlink(missing_ok=True)
        old()
        p, _ = start_rehearsal(tmp_path)
        try:
            for _ in range(50):
                if not conf.is_symlink() and conf.exists() and conf.stat().st_size > 2:
                    break
                time.sleep(0.2)
        finally:
            os.killpg(p.pid, signal.SIGKILL)
            p.wait()
        assert not conf.is_symlink() and conf.stat().st_mode & 0o777 == 0o600
        assert json.loads(conf.read_text())["position"] == 1 and other.read_text() == ""


def test_the_proxys_header_can_be_turned_off(tmp_path):
    from fetchers import wire
    assert read_conf(*start_rehearsal(tmp_path / "1"))["client_ip_header"] == "X-Real-IP"
    d = read_conf(*start_rehearsal(tmp_path / "2", CLIENT_IP_HEADER=""))
    named = {"X-Real-IP": "192.0.2.1"}.get                # the caller's own word: it does not count
    assert wire.visitor(d, named, "198.51.100.7") == wire.client_address(d, named, "198.51.100.7") == "198.51.100.7"
    assert wire.per_address_cap(d) == wire.MAX_PER_ADDRESS


def test_a_start_without_a_data_folder_says_where_the_records_are():
    program = ("import os, runpy, sys; os.environ.pop('DATA_DIR', None); "
               "os.makedirs = lambda *a, **kw: sys.exit('the test ends here'); "
               "runpy.run_path(%r, run_name='__main__')" % START)
    e = dict(os.environ, NET_ID="goosecoin-main-rehearsal", POSITION="1", NODE_URL="http://127.0.0.1:1")
    said = subprocess.run([sys.executable, "-c", program], env=e, capture_output=True, text=True, timeout=30).stderr
    assert "DATA_DIR is not set: the held records are in /tmp/fetcher/a" in said and "the test ends here" in said


MAINNET = dict(NET_ID="goosecoin-main", GENESIS_TIME="")


def with_launch_keys(*secrets):
    """The program, in a build whose launch oracle keys are those of these secrets."""
    return ("-c", "import runpy, sys; sys.path[:0] = [%r]; from goose3 import crypto, params as P; "
                  "keys = tuple(crypto.wallet_keys(bytes.fromhex(s))[0] for s in %r); "
                  "real = P.main_launch_keys(); P.main_launch_keys = lambda: (real[0], real[1], keys); "
                  "runpy.run_path(%r, run_name='__main__')" % (
                      os.path.join(os.path.dirname(START), "..", "..", "chain3"), secrets, START))


def test_a_key_that_replaced_a_launch_key_starts_and_is_told_to_wait(tmp_path):
    with open(tmp_path / "stderr", "w+") as err:
        p, conf = start_rehearsal(tmp_path, stderr=err, FETCHER_SECRET_HEX="5a" * 32, **MAINNET)
        d = read_conf(p, conf)
        err.seek(0)
        said = err.read()
    assert (d["net"], d["position"], d["secret_hex"]) == ("goosecoin-main", 1, "5a" * 32)
    assert "none of the ORACLE_KEYS" in said and "5a" * 32 not in said


def test_a_launch_key_starts_only_at_its_own_number(tmp_path):
    program = with_launch_keys("5a" * 32, "5b" * 32, "5c" * 32)
    said = refusal(tmp_path, program=program, FETCHER_SECRET_HEX="5c" * 32, **MAINNET)
    assert "POSITION must be 2" in said and "5c" * 32 not in said
    assert read_conf(*start_rehearsal(tmp_path, program=program, FETCHER_SECRET_HEX="5b" * 32,
                                      **MAINNET))["position"] == 1


@pytest.mark.parametrize("secret", ["00" * 31 + "02", "00" * 31 + "03", "00" * 31 + "01"])
def test_mainnet_refuses_every_public_test_secret(tmp_path, secret):
    assert "public test secrets" in refusal(tmp_path, FETCHER_SECRET_HEX=secret, **MAINNET)


def refusal(tmp_path, **kw):
    """Start a fetcher that must stop before it writes its config; return what it said."""
    with open(tmp_path / "stderr", "w+") as err:
        p, conf = start_rehearsal(tmp_path, stderr=err, **kw)
        try:
            for _ in range(150):
                if p.poll() is not None or conf.exists():
                    break
                time.sleep(0.2)
            assert not conf.exists(), "the config was written"
            assert p.poll() == 1
        finally:
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass                           # it stopped by itself, as it should
            p.wait()
        err.seek(0)
        return err.read()
