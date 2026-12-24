"""Starts one fetcher (fetchers/a, b or c) with the bridge of rustnode.py in front of its node. Settings
come from the service's variables:

  NET_ID         goosecoin-3 | goosecoin-3-rehearsal | goosecoin-3-test | goosecoin-main |
                 goosecoin-main-rehearsal   (required)
  FETCHER        a | b | c                         (which of the three programs)
  POSITION       0 | 1 | 2                         (its number: its place in the launch list, ascending key
                 order. It never changes: a new oracle key takes the number of the key it replaces)
  FETCHER_SECRET_HEX  goosecoin-3 and goosecoin-main only: this fetcher's oracle secret, 64 hex digits. If it
                 makes one of the ORACLE_KEYS of spec/launch-keys.json (goosecoin-main:
                 spec/launch-keys-mainnet.json), that must be the one at POSITION, or the fetcher does not
                 start. With any other key it starts, says so, and signs nothing until an oracle list on the
                 chain names that key. It is never printed or written anywhere but the fetcher's own config
                 file.
  GENESIS_TIME   the first block time: required on goosecoin-3-test and optional on
                 goosecoin-main-rehearsal (without it the built-in one is used, the same as the seeds'
                 start script); goosecoin-3, goosecoin-3-rehearsal and goosecoin-main have it built in
                 (chain3/goose3/params.py), and where it is built in a value set must be the same
  NODE_URL       the goosenode the blocks come from (https://...)
  SNAPSHOT_URLS  space-separated goosenodes a finished snapshot goes to (default: NODE_URL)
  PEERS          space-separated "number=https://host" of the other two fetchers, numbers as for POSITION
  KESSLER        default https://kesslerathome.org (its public statistics files)
  DATA_DIR       where the fetcher keeps the records wallets handed in (default /tmp/fetcher, which a new deploy
                 empties: give the service a volume and name its folder here, or wallets must send them again)
  PORT           where wallets and the other fetchers reach it (Railway sets it)
  CLIENT_IP_HEADER  the header Railway's proxy puts the caller's address in (default X-Real-IP). Each address
                 may hold only a few of the fetcher's places at once (fetchers/PROTOCOL.md 3a), so it must be
                 a header that the proxy sets itself, whatever the caller sent. Set it empty when no proxy is in
                 front: the caller's own address counts then

On goosecoin-3-test, goosecoin-3-rehearsal and goosecoin-main-rehearsal the oracle keys are the PUBLIC test
keys (goose3.params.ORACLE_SECRETS): anyone can sign a test snapshot with them, which is fine for a test
network. goosecoin-3 and goosecoin-main refuse them: the secret comes only from FETCHER_SECRET_HEX.
goosecoin-main also refuses to start until the build has its first time (the launch pin).

To replace an oracle key: the admin's entry on the chain names the new list, which is in force
ORACLE_DELAY_BLOCKS blocks (about 7 days) later. Only FETCHER_SECRET_HEX of the service that had the old key
changes, at any time before or after that; until the list is in force the other two sign alone. They need no change
and no restart. If the new fetcher has another address, PEERS of the other two must name it. If one entry replaces
two keys, the lower new key takes the lower of the two numbers: it belongs in that service."""

import json
import os
import subprocess
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "..", "chain3"))
from goose3 import crypto, params as P  # noqa: E402

env = os.environ
net = env.get("NET_ID", "")
which = env.get("FETCHER", "a")
if which not in ("a", "b", "c"):
    sys.exit("FETCHER must be a, b or c")
pos = int(env["POSITION"])
if not 0 <= pos <= 2:
    sys.exit("POSITION must be 0, 1 or 2")
if net in ("goosecoin-3", "goosecoin-main"):
    # the launch oracle set is built in; a secret that makes one of its keys must make the one at this position.
    # A key that came later is only on the chain: the fetcher itself waits until the list in force names it
    built_in = P.LAUNCH_GENESIS_TIME if net == "goosecoin-3" else P.MAIN_GENESIS_TIME
    keys_file = "spec/launch-keys.json" if net == "goosecoin-3" else "spec/launch-keys-mainnet.json"
    if built_in is None:
        sys.exit("this build has no %s first time yet (the launch pin): refusing to start" % net)
    raw = env.pop("FETCHER_SECRET_HEX", "").strip().lower()       # not passed on to the child programs
    try:
        secret = bytes.fromhex(raw)
    except ValueError:
        secret = b""
    if len(secret) != 32:
        sys.exit("FETCHER_SECRET_HEX must be 64 hex digits (the value is not shown)")
    ours = (P.launch_keys() if net == "goosecoin-3" else P.main_launch_keys())[2]
    pk = crypto.wallet_keys(secret)[0]
    if pk in P.public_test_keys_and_addresses()[0]:
        sys.exit("%s refuses the public test secrets" % net)
    if pk in ours and pk != ours[pos]:
        sys.exit("FETCHER_SECRET_HEX makes ORACLE_KEYS[%d] of %s, so POSITION must be %d, also after a change of "
                 "the oracle list (the value is not shown)" % (ours.index(pk), keys_file, ours.index(pk)))
    if pk not in ours:
        print("FETCHER_SECRET_HEX makes none of the ORACLE_KEYS of %s: this fetcher signs nothing until an oracle "
              "list on the chain names its key. If no key was replaced, the secret is wrong (the value is not shown)"
              % keys_file, file=sys.stderr, flush=True)
    genesis_time = built_in
    if env.get("GENESIS_TIME") and int(env["GENESIS_TIME"]) != genesis_time:
        sys.exit("GENESIS_TIME %s is not %s's built-in first time %d" % (env["GENESIS_TIME"], net, genesis_time))
elif net in ("goosecoin-3-test", "goosecoin-3-rehearsal", "goosecoin-main-rehearsal"):
    order = sorted((crypto.wallet_keys(s)[0], s) for s in P.ORACLE_SECRETS)
    secret = order[pos][1]
    # the rehearsals' first times are built in (06 §1); the main rehearsal may take its own (as its seeds do),
    # and the test network must be given one
    if net == "goosecoin-3-test":
        genesis_time = int(env["GENESIS_TIME"])
    elif net == "goosecoin-main-rehearsal" and env.get("GENESIS_TIME"):
        genesis_time = int(env["GENESIS_TIME"])
    else:
        genesis_time = P.get_params(net).GENESIS_TIME
else:
    sys.exit("set NET_ID to goosecoin-3, goosecoin-3-rehearsal, goosecoin-3-test, goosecoin-main or goosecoin-main-rehearsal")
node = env["NODE_URL"].rstrip("/")
bridge_port = int(env.get("BRIDGE_PORT", "7200"))
peers = {}
for x in env.get("PEERS", "").split():
    k, v = x.split("=", 1)
    peers[k] = v.rstrip("/")
data = os.path.join(env.get("DATA_DIR", "/tmp/fetcher"), which)
if "DATA_DIR" not in env:
    print("DATA_DIR is not set: the held records are in %s, and a new deploy starts without them" % data,
          file=sys.stderr, flush=True)
now = time.time()
conf = {
    "position": pos,
    "secret_hex": secret.hex(),
    "listen": "0.0.0.0:%s" % env.get("PORT", "7101"),
    "peers": peers,
    "node": "http://127.0.0.1:%d" % bridge_port,
    "view": which,
    "kessler": env.get("KESSLER", "https://kesslerathome.org"),
    "data_dir": data,
    "net": net,
    "genesis_time": genesis_time,
    "params_overrides": {},
    "clock": {"v0": now, "r0": now, "scale": 1.0, "skew": 0.0},
    "client_ip_header": env.get("CLIENT_IP_HEADER", "X-Real-IP"),
}
os.makedirs(data, mode=0o700, exist_ok=True)
path = os.path.join(data, "conf.json")
# the config holds the secret: a new file at every start (an old one would keep its permissions), readable by this
# user only, never printed
if os.path.lexists(path):
    os.unlink(path)
with open(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as f:
    json.dump(conf, f)
del secret, conf
here = os.path.dirname(os.path.abspath(__file__))
snap = env.get("SNAPSHOT_URLS", node).split()
bridge = subprocess.Popen([sys.executable, os.path.join(here, "rustnode.py"), str(bridge_port), net, node] + snap)
time.sleep(1)
root = os.path.abspath(os.path.join(here, "..", ".."))
pp = os.pathsep.join([root, os.path.join(root, "chain3")])
fetcher = subprocess.Popen([sys.executable, "-m", "fetchers." + which, path], cwd=root,
                           env=dict(env, PYTHONPATH=pp))
print("fetcher %s on %s with number %d, node %s, peers %s" % (which, net, pos, node, peers), flush=True)
# one goes, both go: the service restarts as a whole
while bridge.poll() is None and fetcher.poll() is None:
    time.sleep(2)
for p in (bridge, fetcher):
    if p.poll() is None:
        p.terminate()
sys.exit(1)
