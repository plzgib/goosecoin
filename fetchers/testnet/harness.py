"""The harness that runs fetchers against each other (PROTOCOL.md).

It starts the node and the Kessler stand-in as processes, runs the relay between the fetchers in this
process (latency, drops, taps and attack hooks), plays wallets, and starts the fetchers as processes.
Scenarios are in scenarios.py.
"""
import base64, hashlib, heapq, itertools, json, os, random, shutil, signal, subprocess, sys, threading, time, urllib.request
from http.server import ThreadingHTTPServer

from common import ROOT, Clock, JsonHandler, make_params

from goose3 import crypto
from goose3.chain import Wallet
from goose3.params import ORACLE_SECRETS
from goose3 import records as R

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from fetchers import wire  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))


def sha3(b):
    return hashlib.sha3_256(b).hexdigest()


def code_of(addr):
    """08 §9 The code, written again here for the harness."""
    d = hashlib.sha3_256(b"goosecoin|sci-code|" + addr).digest()
    return "goose:" + base64.b32encode(d).decode().lower().rstrip("=")[:16]


def http(method, url, obj=None, headers=None, timeout=10):
    data = None if obj is None else json.dumps(obj).encode()
    req = urllib.request.Request(url, data=data, method=method, headers=dict(headers or {}))
    if data is not None:
        req.add_header("Content-Type", "application/json")
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read() or b"{}")


# ---------------------------------------------------------------------------------------------- relay

class Relay:
    """Between fetchers. Every message is answered at once with {"queued": true} and delivered after
    `latency(i, j, path)` real seconds, unless `drop` says no. `hook(i, j, path, obj)` may return a
    list of (delay, obj) to deliver instead (attacks), or None for normal delivery."""

    def __init__(self, port, targets, log_path, clock, params=None):
        self.port, self.targets, self.clock = port, targets, clock
        # PROTOCOL.md 3a: a message the relay delivers as sent keeps the sender's own wire signature;
        # one a hook changed or made is signed again with the test key of the oracle it is sent as, under the
        # launch list: after a key change the fetchers refuse those
        self.params = params
        self.keys = {i: crypto.wallet_keys(s)[1] for i, s in enumerate(ORACLE_SECRETS)}
        self.latency = lambda i, j, path: random.uniform(0.001, 0.005)
        self.drop = lambda i, j, path, obj: False
        self.hook = lambda i, j, path, obj: None
        self.log = open(log_path, "a", buffering=1)
        self.lock = threading.Lock()
        self.captured = []                       # every message, for scenarios: (vt, i, j, path, obj)
        self.cv = threading.Condition()
        self.heaps = {"records": [], "protocol": []}
        self.seq = itertools.count()
        for lane, n in (("records", 3), ("protocol", 6)):
            for _ in range(n):
                threading.Thread(target=self._worker, args=(lane,), daemon=True).start()
        relay = self

        class H(JsonHandler):
            def do_POST(self):
                parts = self.path.split("/")      # '', 'from', i, 'to', j, rest...
                try:
                    i, j = int(parts[2]), int(parts[4])
                    path = "/" + "/".join(parts[5:])
                    obj = json.loads(self._body())
                except Exception as e:
                    return self._send(400, {"error": repr(e)})
                self._send(200, {"queued": True})
                sig = self.headers.get("X-Goose-Wire")
                relay.route(i, j, path, obj, sig and (self.headers.get("X-Goose-From"), sig))

        ThreadingHTTPServer.allow_reuse_address = True
        self.srv = ThreadingHTTPServer(("127.0.0.1", port), H)
        self.srv.daemon_threads = True
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()

    def route(self, i, j, path, obj, wire_sig=None):
        """wire_sig: the sender's (X-Goose-From, X-Goose-Wire), or None."""
        vt = self.clock.now()
        if path != "/oracle/records":
            with self.lock:
                self.captured.append((vt, i, j, path, obj))
        summary = {k: obj[k] for k in ("export_time", "t", "position") if k in obj}
        if "core" in obj:
            summary["core_sha3"] = sha3(bytes.fromhex(obj["core"]))
        if "records" in obj:
            summary["records"] = len(obj["records"])
        if "user_ids" in obj:
            summary["user_ids"] = obj["user_ids"][:20]
        try:
            plan = self.hook(i, j, path, obj)
        except Exception as e:
            plan = None
            self.log.write(json.dumps({"ev": "hook_error", "err": repr(e)}) + "\n")
        if plan is None:
            if self.drop(i, j, path, obj):
                self.log.write(json.dumps(dict(ev="drop", vt=vt, i=i, j=j, path=path, **summary)) + "\n")
                return
            plan = [(self.latency(i, j, path), obj)]
        if path != "/oracle/records":
            self.log.write(json.dumps(dict(ev="msg", vt=vt, i=i, j=j, path=path, n=len(plan), **summary)) + "\n")
        original = wire.canon(obj)
        for delay, o in plan:
            self.send_later(delay, i, j, path, o, wire_sig if wire.canon(o) == original else None)

    def headers_for(self, i, j, path, obj, wire_sig):
        if wire_sig is not None:                 # the sender's own position: not i after a key change
            return {"X-Goose-From": wire_sig[0], "X-Goose-Wire": wire_sig[1],
                    "X-Goose-Body": sha3(wire.canon(obj))}
        if self.params is None:
            return {"X-Goose-From": str(i)}
        return wire.sign_headers(self.params, self.keys[i], i, j, path, obj)

    def send_later(self, delay, i, j, path, obj, wire_sig=None):
        """Queue a delivery. Two lanes, each with its own workers: records passed on, and everything
        else (proposals, answers, signatures, snapshots), so that the harness process itself does not
        hold protocol messages behind a flood of records, as one process standing in for a network
        otherwise would."""
        lane = "records" if path == "/oracle/records" else "protocol"
        with self.cv:
            heapq.heappush(self.heaps[lane], (time.time() + max(0.0, delay), next(self.seq), i, j, path, obj, wire_sig))
            self.cv.notify_all()

    def _worker(self, lane):
        while True:
            with self.cv:
                while True:
                    h = self.heaps[lane]
                    now = time.time()
                    if h and h[0][0] <= now:
                        _, _, i, j, path, obj, wire_sig = heapq.heappop(h)
                        break
                    self.cv.wait(min(0.05, (h[0][0] - now)) if h else 0.05)
            try:
                http("POST", self.targets[j] + path, obj, self.headers_for(i, j, path, obj, wire_sig), timeout=30)
            except Exception as e:
                self.log.write(json.dumps({"ev": "deliver_fail", "i": i, "j": j, "path": path, "err": repr(e)}) + "\n")

    def inject(self, i, j, path, obj, delay=0.0):
        """Send a message as if fetcher i sent it (the dishonest operator of i)."""
        self.log.write(json.dumps({"ev": "inject", "vt": self.clock.now(), "i": i, "j": j, "path": path,
                                   "t": obj.get("t"), "core_sha3": sha3(bytes.fromhex(obj["core"])) if "core" in obj else None}) + "\n")
        self.send_later(delay, i, j, path, obj)


# ---------------------------------------------------------------------------------------------- network

class Net:
    def __init__(self, name, impls=("a", "b", "c"), overrides=None, knobs=None, scale=60.0, base_port=None,
                 skews=None, start_fetchers=True, start=None, knobs_per=None, run_root="/tmp/claude-0/fetch-runs"):
        self.name = name
        self.dir = os.path.join(run_root, name)
        shutil.rmtree(self.dir, ignore_errors=True)
        os.makedirs(self.dir)
        self.impls = list(impls)
        self.n = len(self.impls)
        self.overrides = dict(overrides or {})
        self.base_port = base_port or int(os.environ.get("FETCH_BASE_PORT", "7000"))
        base_port = self.base_port
        r0 = time.time()
        self.genesis_time = 1800000000
        self.clock_conf = {"v0": self.genesis_time + 60, "r0": r0, "scale": scale, "skew": 0.0}
        self.clock = Clock.from_conf(self.clock_conf)
        self.conf = {"net": "goosecoin-3-test", "genesis_time": self.genesis_time, "params_overrides": self.overrides}
        self.p = make_params(self.conf)
        self.procs = {}
        self.node_url = "http://127.0.0.1:%d" % (base_port + 200)
        self.kess_url = "http://127.0.0.1:%d" % (base_port + 300)
        self.fetch_urls = {i: "http://127.0.0.1:%d" % (base_port + 101 + i) for i in range(self.n)}
        self.relay = Relay(base_port, self.fetch_urls, os.path.join(self.dir, "relay.jsonl"), self.clock, self.p)
        self.knobs = [dict(DEFAULT_KNOBS, **(knobs or {})) for _ in range(self.n)]
        for i, kv in (knobs_per or {}).items():
            self.knobs[i].update(kv)
        self.skews = list(skews or [0.0] * self.n)
        self.secrets = list(ORACLE_SECRETS)      # of each fetcher; a scenario that replaces a key changes it
        self._start_node()
        self._start_kessler()
        if start_fetchers:
            for i in (range(self.n) if start is None else start):
                self.start_fetcher(i)

    # processes
    def _spawn(self, key, args, cwd):
        out = open(os.path.join(self.dir, key + ".out"), "a")
        env = dict(os.environ, PYTHONUNBUFFERED="1")
        self.procs[key] = subprocess.Popen(args, cwd=cwd, stdout=out, stderr=subprocess.STDOUT, env=env,
                                           start_new_session=True)

    def _start_node(self):
        c = dict(self.conf, listen="127.0.0.1:%d" % (self.base_port + 200), clock=self.clock_conf,
                 log=os.path.join(self.dir, "node.jsonl"))
        path = os.path.join(self.dir, "node.json")
        json.dump(c, open(path, "w"))
        self._spawn("node", [sys.executable, "node.py", path], HERE)
        self._wait_url(self.node_url + "/tip")

    def _start_kessler(self):
        path = os.path.join(self.dir, "kessler.json")
        json.dump({"listen": "127.0.0.1:%d" % (self.base_port + 300)}, open(path, "w"))
        self._spawn("kessler", [sys.executable, "kessler.py", path], HERE)
        time.sleep(0.5)

    def fetcher_conf(self, i):
        peers = {str(j): "http://127.0.0.1:%d/from/%d/to/%d" % (self.base_port, i, j) for j in range(self.n) if j != i}
        d = os.path.join(self.dir, "f%d" % i)
        os.makedirs(d, exist_ok=True)
        clk = dict(self.clock_conf, skew=self.skews[i])
        return dict(self.conf, position=i, secret_hex=self.secrets[i].hex(), trust_sender_header=True,
                    listen="127.0.0.1:%d" % (self.base_port + 101 + i), peers=peers, node=self.node_url,
                    view="v%d" % i, kessler=self.kess_url, data_dir=d, clock=clk, knobs=self.knobs[i])

    def start_fetcher(self, i):
        c = self.fetcher_conf(i)
        path = os.path.join(self.dir, "f%d.json" % i)
        json.dump(c, open(path, "w"))
        self._spawn("f%d" % i, [sys.executable, "-m", "fetchers." + self.impls[i], path], ROOT)
        self._wait_url(self.fetch_urls[i] + "/status", 60)

    def stop_fetcher(self, i):
        p = self.procs.pop("f%d" % i, None)
        if p:
            os.killpg(p.pid, signal.SIGKILL)
            p.wait()

    def _wait_url(self, url, timeout=30):
        t0 = time.time()
        while time.time() - t0 < timeout:
            try:
                urllib.request.urlopen(url, timeout=2).read()
                return
            except Exception:
                time.sleep(0.2)
        raise RuntimeError("not up: " + url)

    def close(self):
        for k in list(self.procs):
            p = self.procs.pop(k)
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except Exception:
                pass
        self.relay.srv.shutdown()
        self.relay.srv.server_close()
        time.sleep(1.0)

    # time
    def now(self):
        return self.clock.now()

    def sleep_v(self, vseconds):
        time.sleep(max(0.0, vseconds / self.clock.scale))

    def wait_until(self, pred, vtimeout, step_v=10, what=""):
        end = self.now() + vtimeout
        while self.now() < end:
            r = pred()
            if r:
                return r
            self.sleep_v(step_v)
        raise TimeoutError("timed out waiting for " + what)

    def tip(self):
        return http("GET", self.node_url + "/tip")["height"]

    def wait_height(self, h, what=""):
        return self.wait_until(lambda: self.tip() >= h, (h - self.tip() + 5) * self.p.BLOCK_TIME * 3, 30,
                               what or "height %d" % h)

    # node and Kessler
    def ctl(self, path, obj):
        return http("POST", self.node_url + "/ctl/" + path, obj)

    def included(self):
        return http("GET", self.node_url + "/included")["included"]

    def users(self):
        return http("GET", self.node_url + "/state/users")

    def publish(self, update_time, users=None, xml=None, tables_delay=2280, user_delay=2280):
        """Kessler's pace: tables.xml's update_time is the export, both files appear ~38 minutes later."""
        obj = {"update_time": update_time, "tables_lm": update_time + tables_delay}
        if users is not None:
            obj["users"] = users
        if xml is not None:
            obj["xml"] = xml
        obj["user_lm"] = update_time + user_delay
        return http("POST", self.kess_url + "/ctl/publish", obj)

    # fetchers
    def status(self, i):
        return http("GET", self.fetch_urls[i] + "/status")

    def events(self, i):
        path = os.path.join(self.dir, "f%d" % i, "events.jsonl")
        out = []
        if os.path.exists(path):
            for line in open(path):
                try:
                    out.append(json.loads(line))
                except Exception:
                    pass
        return out

    def submit(self, rec, kind, sender="198.51.100.1", only=None):
        h = {"X-Goose-Sender": sender}
        res = {}
        for i in range(self.n):
            if only is not None and i not in only:
                continue
            try:
                res[i] = http("POST", self.fetch_urls[i] + "/submit", {"type": kind, "hex": rec.encode().hex()}, h)
            except Exception as e:
                res[i] = {"error": repr(e)}
        return res


DEFAULT_KNOBS = {"ready_delay": 1200, "turn_length": 300, "copy_life": 300, "export_period": 14400,
                 "fetch_every": 120, "future_limit": 600, "base_step": 120, "base_depth": 12,
                 "request_life_blocks": 40320, "made_ahead": 12, "per_sender_queue": 4,
                 "fixed_set": True}


# ---------------------------------------------------------------------------------------------- wallets

class Account:
    """One Kessler account with the GOOSE wallet(s) that claim it."""

    def __init__(self, uid, wallet_n, credit="1000.000000", team=79):
        self.uid = uid
        self.w = Wallet.from_int(wallet_n)
        self.credit = credit
        self.team = team
        self.name_code_addr = self.w.addr          # the address whose code is in the name
        self.extra_name = ""

    def row(self):
        name = "acct %d [%s]%s" % (self.uid, code_of(self.name_code_addr), self.extra_name)
        return {"id": self.uid, "name": name, "total_credit": self.credit, "teamid": self.team}


def request(p, uid, wallet, made, old=None):
    pk, sk = crypto.wallet_keys(wallet.secret)
    old_ks = None if old is None else crypto.wallet_keys(old.secret)
    return R.sign_request(p, uid, wallet.addr, made, pk, sk, old=old_ks)


def keep(p, uid, wallet, made):
    pk, sk = crypto.wallet_keys(wallet.secret)
    return R.sign_keep(p, uid, wallet.addr, made, pk, sk)


def base_users():
    """The anonymised real Kessler file as rows of raw XML."""
    import re
    xml = open(os.path.join(HERE, "data", "users-2026-11-30.xml")).read()
    return [{"raw": m} for m in re.findall(r"<user>.*?</user>", xml, re.S)]


def decode_core(core_hex):
    from goose3.codec import _Reader, _frame_snapshot
    return _frame_snapshot(_Reader(bytes.fromhex(core_hex) + b"\x00"))


class WalletPost:
    """What wallets do (08 §10.4): send each record to every fetcher, and again every 5 minutes, until
    the chain shows the user paying the address (requests) or until it is withdrawn."""

    def __init__(self, net, every_v=300):
        self.net, self.every_v = net, every_v
        self.items = {}                 # key -> (rec, kind, sender, only)
        self.lock = threading.Lock()
        self.stopped = False
        threading.Thread(target=self._loop, daemon=True).start()

    def add(self, key, rec, kind, sender="198.51.100.1", only=None):
        with self.lock:
            self.items[key] = (rec, kind, sender, only)
        self.net.submit(rec, kind, sender, only)

    def remove(self, key):
        with self.lock:
            self.items.pop(key, None)

    def _loop(self):
        while not self.stopped:
            self.net.sleep_v(self.every_v)
            try:
                users = self.net.users()["users"]
            except Exception:
                continue
            with self.lock:
                items = list(self.items.items())
            for key, (rec, kind, sender, only) in items:
                if kind == "request":
                    u = users.get(str(rec.user_id))
                    if u and u["addr"] == rec.addr.hex():
                        self.remove(key)
                        continue
                try:
                    self.net.submit(rec, kind, sender, only)
                except Exception:
                    pass
