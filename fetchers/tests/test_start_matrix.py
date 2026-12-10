"""Characterization of fetchers/deploy/start.py at main 191038a (issue 67): every NET_ID, key source and
genesis-time case, and every refusal, so that a rewrite of the start-up cannot change one silently.

The tests run start.py itself through start_probe.py: nothing is started, but the config file it writes and the
programs it would start are recorded. The live networks' paths use PUBLIC THROWAWAY keys (start_probe.py); no
real oracle secret is read or needed. Cases that are odd today (a crash instead of a message) are pinned as they
are and marked "today:" so a change is seen and decided, not made by accident.
"""
import json
import os
import stat
import subprocess
import sys

import pytest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
PROBE = os.path.join(HERE, "start_probe.py")
sys.path.insert(0, os.path.join(ROOT, "chain3"))
from goose3 import crypto, params as P  # noqa: E402

from fetchers.tests import start_probe as SP  # noqa: E402

CLEAN = ("NET_ID", "FETCHER", "POSITION", "FETCHER_SECRET_HEX", "GENESIS_TIME", "NODE_URL", "SNAPSHOT_URLS", "PEERS",
         "KESSLER", "PORT", "CLIENT_IP_HEADER", "BRIDGE_PORT", "DATA_DIR")
NETS_LIVE = ("goosecoin-3", "goosecoin-main")
NETS_OPEN = ("goosecoin-3-test", "goosecoin-3-rehearsal", "goosecoin-main-rehearsal")
ALL_NETS = NETS_LIVE + NETS_OPEN
LIVE_TIME = {"goosecoin-3": P.LAUNCH_GENESIS_TIME, "goosecoin-main": P.MAIN_GENESIS_TIME}
LIVE_KEYS_FILE = {"goosecoin-3": "spec/launch-keys.json", "goosecoin-main": "spec/launch-keys-mainnet.json"}
THROW = SP.THROWAWAY_SECRETS
PUBLIC_BY_POS = [s for _, s in sorted((crypto.wallet_keys(s)[0], s) for s in P.ORACLE_SECRETS)]
THROW_BY_POS = [s for _, s in sorted((crypto.wallet_keys(s)[0], s) for s in THROW)]


class Run:
    def __init__(self, r, tmp):
        self.rc, self.out, self.err = r.returncode, r.stdout, r.stderr
        self.text = r.stdout + r.stderr
        self.conf_path = None
        self.conf = None
        self.calls = None
        for p in (tmp / "data").glob("*/conf.json"):
            self.conf_path, self.conf = p, json.loads(p.read_text())
        out = tmp / "popen.json"
        self.calls = json.loads(out.read_text()) if out.exists() else None

    @property
    def started(self):
        return bool(self.calls)


def start(tmp_path, keys="", nopin=False, **env):
    e = {k: v for k, v in os.environ.items() if k not in CLEAN}
    e.update(NODE_URL="http://node.test/", DATA_DIR=str(tmp_path / "data"), PROBE_OUT=str(tmp_path / "popen.json"))
    if keys:
        e["PROBE_KEYS"] = keys
    if nopin:
        e["PROBE_NOPIN"] = "1"
    e.update({k: str(v) for k, v in env.items() if v is not None})
    for k, v in env.items():
        if v is None:
            e.pop(k, None)
    r = subprocess.run([sys.executable, PROBE], env=e, capture_output=True, text=True, timeout=60)
    return Run(r, tmp_path)


def refused(run, words):
    assert run.rc != 0 and not run.started and run.conf is None, run.text
    assert words in run.text, run.text


# ------------------------------------------------------------------------------------- network and position

@pytest.mark.parametrize("net", ["", "goosecoin-nope", "GOOSECOIN-MAIN", "goosecoin-3-xmrig", "goosecoin-main "])
def test_today_unknown_missing_or_untrimmed_network_is_refused(tmp_path, net):
    r = start(tmp_path, POSITION=0, NET_ID=net)
    refused(r, "set NET_ID to")
    for n in ALL_NETS:
        assert n in r.text      # the message names the five networks


def test_no_network_variable_at_all_is_refused(tmp_path):
    refused(start(tmp_path, POSITION=0), "set NET_ID to")


@pytest.mark.parametrize("pos", ["3", "-1", "9"])
def test_position_outside_0_to_2_is_refused(tmp_path, pos):
    refused(start(tmp_path, NET_ID="goosecoin-3-rehearsal", POSITION=pos), "POSITION must be 0, 1 or 2")


@pytest.mark.parametrize("pos", [None, "", "x", "1.5"])
def test_today_a_missing_or_non_numeric_position_crashes(tmp_path, pos):
    r = start(tmp_path, NET_ID="goosecoin-3-rehearsal", POSITION=pos)
    assert r.rc != 0 and not r.started and r.conf is None
    assert ("KeyError" if pos is None else "ValueError") in r.err


def test_today_position_is_checked_before_the_network(tmp_path):
    refused(start(tmp_path, NET_ID="goosecoin-nope", POSITION="7"), "POSITION must be 0, 1 or 2")


# ------------------------------------------------------------------------ the open networks (public test keys)

@pytest.mark.parametrize("net", NETS_OPEN)
@pytest.mark.parametrize("pos", [0, 1, 2])
def test_open_nets_use_the_public_test_secret_at_the_position(tmp_path, net, pos):
    r = start(tmp_path, NET_ID=net, POSITION=pos, GENESIS_TIME="1800000123" if net == "goosecoin-3-test" else None)
    assert r.started, r.text
    assert r.conf["secret_hex"] == PUBLIC_BY_POS[pos].hex()
    assert r.conf["position"] == pos and r.conf["net"] == net


@pytest.mark.parametrize("net", NETS_OPEN)
def test_open_nets_ignore_a_fetcher_secret(tmp_path, net):
    r = start(tmp_path, NET_ID=net, POSITION=1, FETCHER_SECRET_HEX="aa" * 32,
              GENESIS_TIME="1800000123" if net == "goosecoin-3-test" else None)
    assert r.conf["secret_hex"] == PUBLIC_BY_POS[1].hex()


def test_test_net_needs_its_first_time(tmp_path):
    r = start(tmp_path, NET_ID="goosecoin-3-test", POSITION=0)
    assert r.rc != 0 and not r.started and "KeyError" in r.err and "GENESIS_TIME" in r.err     # today: a crash


def test_test_net_takes_the_given_first_time(tmp_path):
    assert start(tmp_path, NET_ID="goosecoin-3-test", POSITION=0, GENESIS_TIME="1800000123").conf["genesis_time"] == 1800000123


def test_today_a_non_numeric_first_time_on_the_test_net_crashes(tmp_path):
    r = start(tmp_path, NET_ID="goosecoin-3-test", POSITION=0, GENESIS_TIME="soon")
    assert r.rc != 0 and not r.started and "ValueError" in r.err


def test_rehearsal_has_its_first_time_built_in_and_ignores_a_given_one(tmp_path):
    built_in = P.get_params("goosecoin-3-rehearsal").GENESIS_TIME
    assert start(tmp_path / "a", NET_ID="goosecoin-3-rehearsal", POSITION=0).conf["genesis_time"] == built_in
    # today: a GENESIS_TIME on goosecoin-3-rehearsal is not even read
    assert start(tmp_path / "b", NET_ID="goosecoin-3-rehearsal", POSITION=0, GENESIS_TIME="1796000000").conf["genesis_time"] == built_in


def test_main_rehearsal_takes_a_given_first_time_or_the_built_in_one(tmp_path):
    assert start(tmp_path / "a", NET_ID="goosecoin-main-rehearsal", POSITION=0).conf["genesis_time"] == P.MAIN_REHEARSAL_GENESIS_TIME
    assert start(tmp_path / "b", NET_ID="goosecoin-main-rehearsal", POSITION=0, GENESIS_TIME="1796704627").conf["genesis_time"] == 1796704627
    assert start(tmp_path / "c", NET_ID="goosecoin-main-rehearsal", POSITION=0, GENESIS_TIME="").conf["genesis_time"] == P.MAIN_REHEARSAL_GENESIS_TIME


def test_today_a_non_numeric_first_time_on_the_main_rehearsal_crashes(tmp_path):
    r = start(tmp_path, NET_ID="goosecoin-main-rehearsal", POSITION=0, GENESIS_TIME="soon")
    assert r.rc != 0 and not r.started and "ValueError" in r.err


# ---------------------------------------------------------------- the live networks (secret from the variable)

@pytest.mark.parametrize("net", NETS_LIVE)
@pytest.mark.parametrize("pos", [0, 1, 2])
def test_live_net_accepts_the_secret_that_makes_its_key(tmp_path, net, pos):
    r = start(tmp_path, keys="throwaway", NET_ID=net, POSITION=pos, FETCHER_SECRET_HEX=THROW_BY_POS[pos].hex())
    assert r.started, r.text
    assert r.conf["secret_hex"] == THROW_BY_POS[pos].hex()
    assert r.conf["genesis_time"] == LIVE_TIME[net] and r.conf["net"] == net and r.conf["position"] == pos


@pytest.mark.parametrize("net", NETS_LIVE)
def test_live_net_secret_is_read_as_trimmed_lower_case(tmp_path, net):
    r = start(tmp_path, keys="throwaway", NET_ID=net, POSITION=2, FETCHER_SECRET_HEX="  " + THROW_BY_POS[2].hex().upper() + "\n")
    assert r.started and r.conf["secret_hex"] == THROW_BY_POS[2].hex()


@pytest.mark.parametrize("net", NETS_LIVE)
@pytest.mark.parametrize("bad", [None, "", "   ", "zz" * 32, "ab" * 31, "ab" * 33, "ab" * 31 + "a", "0x" + "ab" * 31])
def test_live_net_refuses_a_missing_or_malformed_secret(tmp_path, net, bad):
    r = start(tmp_path, keys="throwaway", NET_ID=net, POSITION=0, FETCHER_SECRET_HEX=bad)
    refused(r, "FETCHER_SECRET_HEX must be 64 hex digits")
    assert "(the value is not shown)" in r.text
    if bad and bad.strip():
        assert bad.strip() not in r.text


@pytest.mark.parametrize("net", NETS_LIVE)
@pytest.mark.parametrize("pos", [0, 1, 2])
def test_live_net_refuses_a_secret_that_makes_another_key(tmp_path, net, pos):
    other = THROW_BY_POS[(pos + 1) % 3]
    r = start(tmp_path, keys="throwaway", NET_ID=net, POSITION=pos, FETCHER_SECRET_HEX=other.hex())
    refused(r, "does not make ORACLE_KEYS[%d] of %s" % (pos, LIVE_KEYS_FILE[net]))
    assert other.hex() not in r.text


@pytest.mark.parametrize("net", NETS_LIVE)
def test_live_net_with_the_real_launch_keys_refuses_a_made_up_secret(tmp_path, net):
    made_up = ("12" * 32)
    r = start(tmp_path, NET_ID=net, POSITION=0, FETCHER_SECRET_HEX=made_up)
    refused(r, "does not make ORACLE_KEYS[0] of %s" % LIVE_KEYS_FILE[net])
    assert made_up not in r.text


@pytest.mark.parametrize("net", NETS_LIVE)
def test_live_net_with_the_real_launch_keys_refuses_the_public_test_secrets(tmp_path, net):
    r = start(tmp_path, NET_ID=net, POSITION=0, FETCHER_SECRET_HEX=PUBLIC_BY_POS[0].hex())
    refused(r, "does not make ORACLE_KEYS[0]")


@pytest.mark.parametrize("net", NETS_LIVE)
@pytest.mark.parametrize("pos", [0, 1, 2])
def test_live_net_refuses_the_public_test_secrets_even_when_they_make_the_key(tmp_path, net, pos):
    """If a launch key list ever held the public test keys, the secret would pass the key check and be refused here."""
    r = start(tmp_path, keys="public", NET_ID=net, POSITION=pos, FETCHER_SECRET_HEX=PUBLIC_BY_POS[pos].hex())
    refused(r, "%s refuses the public test oracle secrets" % net)


@pytest.mark.parametrize("net", NETS_LIVE)
def test_live_net_refuses_to_start_before_its_first_time_is_pinned(tmp_path, net):
    r = start(tmp_path, keys="throwaway", nopin=True, NET_ID=net, POSITION=0, FETCHER_SECRET_HEX=THROW_BY_POS[0].hex())
    refused(r, "this build has no %s first time yet (the launch pin)" % net)
    assert THROW_BY_POS[0].hex() not in r.text


@pytest.mark.parametrize("net", NETS_LIVE)
def test_live_net_takes_a_first_time_only_when_it_is_the_built_in_one(tmp_path, net):
    ok = start(tmp_path / "a", keys="throwaway", NET_ID=net, POSITION=0, FETCHER_SECRET_HEX=THROW_BY_POS[0].hex(),
               GENESIS_TIME=LIVE_TIME[net])
    assert ok.started and ok.conf["genesis_time"] == LIVE_TIME[net]
    blank = start(tmp_path / "b", keys="throwaway", NET_ID=net, POSITION=0, FETCHER_SECRET_HEX=THROW_BY_POS[0].hex(), GENESIS_TIME="")
    assert blank.started and blank.conf["genesis_time"] == LIVE_TIME[net]
    other = start(tmp_path / "c", keys="throwaway", NET_ID=net, POSITION=0, FETCHER_SECRET_HEX=THROW_BY_POS[0].hex(),
                  GENESIS_TIME=LIVE_TIME[net] + 1)
    refused(other, "GENESIS_TIME %d is not %s's built-in first time %d" % (LIVE_TIME[net] + 1, net, LIVE_TIME[net]))


def test_today_a_non_numeric_first_time_on_a_live_net_crashes(tmp_path):
    r = start(tmp_path, keys="throwaway", NET_ID="goosecoin-main", POSITION=0, FETCHER_SECRET_HEX=THROW_BY_POS[0].hex(), GENESIS_TIME="soon")
    assert r.rc != 0 and not r.started and "ValueError" in r.err


def test_today_the_check_order_on_a_live_net(tmp_path):
    """Pinned as it is today, not as a rule: pin, then secret form, then key, then test secrets, then first time."""
    r = start(tmp_path / "a", keys="throwaway", nopin=True, NET_ID="goosecoin-main", POSITION=0, FETCHER_SECRET_HEX="")
    refused(r, "launch pin")
    r = start(tmp_path / "b", keys="throwaway", NET_ID="goosecoin-main", POSITION=0, FETCHER_SECRET_HEX="", GENESIS_TIME="5")
    refused(r, "FETCHER_SECRET_HEX must be 64 hex digits")
    r = start(tmp_path / "c", keys="throwaway", NET_ID="goosecoin-main", POSITION=0, FETCHER_SECRET_HEX=THROW_BY_POS[1].hex(), GENESIS_TIME="5")
    refused(r, "does not make ORACLE_KEYS[0]")


def test_the_secret_is_not_passed_on_to_the_programs_it_starts(tmp_path):
    r = start(tmp_path, keys="throwaway", NET_ID="goosecoin-main", POSITION=0, FETCHER_SECRET_HEX=THROW_BY_POS[0].hex())
    assert r.started and len(r.calls) == 2
    assert all(c["env"] for c in r.calls)          # the bridge (no env=) is read from the inherited environment
    for c in r.calls:
        assert "FETCHER_SECRET_HEX" not in c["env"]
        assert THROW_BY_POS[0].hex() not in " ".join(c["args"])
    assert THROW_BY_POS[0].hex() not in r.text


# ------------------------------------------------------------------------------------ the config and the children

def test_config_file_is_private_and_holds_the_defaults(tmp_path):
    r = start(tmp_path, NET_ID="goosecoin-3-rehearsal", POSITION=2)
    assert stat.S_IMODE(os.stat(r.conf_path).st_mode) == 0o600
    assert stat.S_IMODE(os.stat(os.path.dirname(r.conf_path)).st_mode) == 0o700
    d = r.conf
    assert os.path.basename(os.path.dirname(r.conf_path)) == "a"                   # FETCHER defaults to a
    assert d["data_dir"] == os.path.dirname(r.conf_path)
    assert d["listen"] == "0.0.0.0:7101" and d["peers"] == {}
    assert d["node"] == "http://127.0.0.1:7200" and d["view"] == "a"
    assert d["kessler"] == "https://kesslerathome.org" and d["client_ip_header"] == "X-Real-IP"
    assert d["params_overrides"] == {} and d["clock"]["scale"] == 1.0 and d["clock"]["skew"] == 0.0
    assert d["clock"]["v0"] == d["clock"]["r0"]
    assert set(d) == {"position", "secret_hex", "listen", "peers", "node", "view", "kessler", "data_dir", "net",
                      "genesis_time", "params_overrides", "clock", "client_ip_header"}


@pytest.mark.parametrize("which", ["a", "b", "c"])
def test_fetcher_choice_names_the_program_the_folder_and_the_view(tmp_path, which):
    r = start(tmp_path, NET_ID="goosecoin-3-rehearsal", POSITION=0, FETCHER=which)
    assert r.conf["view"] == which and r.conf_path.parent.name == which
    assert len(r.calls) == 2
    assert r.calls[1]["args"][1:3] == ["-m", "fetchers." + which] and r.calls[1]["args"][3] == str(r.conf_path)


def test_settings_from_the_service_variables(tmp_path):
    r = start(tmp_path, NET_ID="goosecoin-3-rehearsal", POSITION=1, FETCHER="b", NODE_URL="https://node.test:8475///",
              PORT="8080", KESSLER="https://k.test", CLIENT_IP_HEADER="X-Forwarded-For", BRIDGE_PORT="7300",
              PEERS="0=https://f0.test/ 2=https://f2.test///")
    assert r.conf["listen"] == "0.0.0.0:8080" and r.conf["kessler"] == "https://k.test"
    assert r.conf["client_ip_header"] == "X-Forwarded-For" and r.conf["node"] == "http://127.0.0.1:7300"
    assert r.conf["peers"] == {"0": "https://f0.test", "2": "https://f2.test"}
    bridge, fetcher = r.calls
    assert bridge["args"][1].endswith(os.path.join("fetchers", "deploy", "rustnode.py"))
    assert bridge["args"][2:] == ["7300", "https://node.test:8475", "https://node.test:8475"]   # node, then its own snapshot target


def test_snapshot_targets_can_be_a_list(tmp_path):
    r = start(tmp_path, NET_ID="goosecoin-3-rehearsal", POSITION=0, SNAPSHOT_URLS="https://n1.test https://n2.test")
    assert r.calls[0]["args"][2:] == ["7200", "http://node.test", "https://n1.test", "https://n2.test"]


def test_children_get_the_repository_on_their_python_path(tmp_path):
    r = start(tmp_path, NET_ID="goosecoin-3-rehearsal", POSITION=0)
    fetcher = r.calls[1]
    assert fetcher["cwd"] == ROOT and fetcher["pythonpath"].split(os.pathsep) == [ROOT, os.path.join(ROOT, "chain3")]


def test_today_a_missing_node_or_a_bad_peer_crashes(tmp_path):
    r = start(tmp_path / "a", NET_ID="goosecoin-3-rehearsal", POSITION=0, NODE_URL=None)
    assert r.rc != 0 and not r.started and "KeyError" in r.err and "NODE_URL" in r.err
    r = start(tmp_path / "b", NET_ID="goosecoin-3-rehearsal", POSITION=0, PEERS="https://nobody.test")
    assert r.rc != 0 and not r.started and "ValueError" in r.err


def test_one_goes_both_go(tmp_path):
    """After starting, start.py exits with 1 as soon as either program has ended: nothing but 1 ever ends it."""
    r = start(tmp_path, NET_ID="goosecoin-3-rehearsal", POSITION=0)
    assert r.started and r.rc == 1
    assert "fetcher a on goosecoin-3-rehearsal at position 0, node http://node.test, peers {}" in r.out


def test_today_an_unchecked_fetcher_name(tmp_path):
    """FETCHER is not checked at all (it names a folder and a module)."""
    r = start(tmp_path / "a", NET_ID="goosecoin-3-rehearsal", POSITION=0, FETCHER="zz")
    assert r.started and r.calls[1]["args"][1:3] == ["-m", "fetchers.zz"] and r.conf_path.parent.name == "zz"
