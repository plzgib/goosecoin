"""The fetchers' node calls (fetchers/PROTOCOL.md §4) answered from a Rust goosenode of the public
test network: GET /tip, /block/H, /blocks; POST /snapshot. A small local bridge, so the three test
fetchers run unchanged against the real test chain. Not a chain rule; nothing here is trusted: the
fetchers apply every block themselves with the reviewed library.

    python3 rustnode.py LISTEN_PORT NODE_URL [SNAPSHOT_URL ...]

NODE_URL is the node the blocks come from; a finished snapshot goes to every SNAPSHOT_URL (default:
NODE_URL) at /p2p/snapshot."""

import hashlib
import json
import struct
import sys
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

NODE = ""
SNAP_TO = []
MAX_BLOCKS = 100
FALLBACK_MAX_BLOCKS = 16
BATCH_BYTES = 1_500_000
HEADER_LEN = 194

_TAG_LOCK = threading.Lock()
_TAG_CACHE = {}


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **kw):
        return None


_OPENER = urllib.request.build_opener(_NoRedirect)


def _block_tag_prefix(net_id):
    tag = (net_id + "/block").encode("ascii")
    if len(tag) > 255:
        raise ValueError("net_id tag too long")
    return bytes([len(tag)]) + tag


def _remember_net_id(node_url, st):
    nid = st.get("net_id") if isinstance(st, dict) else None
    if isinstance(nid, str) and nid:
        pref = _block_tag_prefix(nid)
        with _TAG_LOCK:
            _TAG_CACHE[node_url] = pref
        return pref
    return None


def _tag_prefix_for(node_url):
    with _TAG_LOCK:
        pref = _TAG_CACHE.get(node_url)
    if pref is not None:
        return pref
    st = call(node_url + "/api/status")
    pref = _remember_net_id(node_url, st)
    if pref is None:
        raise ValueError("node status missing net_id")
    return pref


def call(url, body=None, timeout=20):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, headers={"Content-Type": "application/json",
                                                          "User-Agent": "goosecoin-fetcher-bridge"})
    end = time.monotonic() + timeout
    with _OPENER.open(req, timeout=timeout) as r:
        sock = getattr(getattr(getattr(r, "fp", None), "raw", None), "_sock", None)
        buf = bytearray()
        while len(buf) <= (1 << 24):
            left = end - time.monotonic()
            if left <= 0:
                raise TimeoutError("node response took too long")
            if sock is not None:
                try:
                    sock.settimeout(max(0.05, left))
                except OSError:
                    pass
            chunk = r.read1(65536)
            if not chunk:
                break
            buf += chunk
        if len(buf) > (1 << 24):
            raise ValueError("node response too large")
        return json.loads(bytes(buf))


def block_at(h):
    b = call("%s/api/block?height=%d" % (NODE, h))
    hdr = bytes.fromhex(b["header"])
    # the header's prev is bytes 10..42 (01 §5: version u16, height u64, prev bytes[32], ...)
    return {"height": int(b["height"]), "id": b["id"], "prev": hdr[10:42].hex(), "hex": b["block"]}


def blocks_batch(a, limit):
    """Fetch up to `limit` consecutive blocks starting at height `a` in a single /p2p/blocks call
    so syncing past goosenode's per-IP read burst does not trigger 429s; fall back to /api/block
    only if /p2p/blocks returns 404 (non-public node)."""
    a = max(1, int(a))
    limit = min(int(limit), MAX_BLOCKS)
    if limit <= 0:
        return []
    pref = _tag_prefix_for(NODE)
    try:
        resp = call("%s/p2p/blocks?from=%d&bytes=%d" % (NODE, a, BATCH_BYTES))
    except urllib.error.HTTPError as e:
        if e.code != 404:
            raise
        st = call(NODE + "/api/status")
        _remember_net_id(NODE, st)
        tip = int(st["height"])
        b = min(tip, a + min(limit, FALLBACK_MAX_BLOCKS) - 1)
        return [block_at(h) for h in range(a, b + 1)]
    raw_list = resp.get("blocks") if isinstance(resp, dict) else None
    if not isinstance(raw_list, list):
        raise ValueError("node /p2p/blocks missing blocks list")
    out = []
    for idx, hexs in enumerate(raw_list[:limit]):
        raw = bytes.fromhex(hexs)
        if len(raw) < HEADER_LEN:
            raise ValueError("truncated block from /p2p/blocks")
        h = struct.unpack_from("<Q", raw, 2)[0]
        if h != a + idx:
            raise ValueError("unexpected block height from /p2p/blocks")
        bid = hashlib.sha3_256(pref + raw[:HEADER_LEN]).hexdigest()
        out.append({"height": h, "id": bid, "prev": raw[10:42].hex(), "hex": hexs})
    return out


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, code, obj):
        b = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def do_GET(self):
        path, _, qs = self.path.partition("?")
        q = dict(x.split("=", 1) for x in qs.split("&") if "=" in x)
        try:
            if path == "/tip":
                st = call(NODE + "/api/status")
                _remember_net_id(NODE, st)
                return self.send(200, {"height": int(st["height"]), "id": st["tip"], "time": int(st["time"])})
            if path.startswith("/block/"):
                h = int(path[len("/block/"):])
                if h < 1:
                    return self.send(404, {"error": "no block at that height"})
                return self.send(200, block_at(h))
            if path == "/blocks":
                a = max(1, int(q.get("from", 1)))
                m = int(q.get("max", MAX_BLOCKS))
                return self.send(200, {"blocks": blocks_batch(a, m)})
        except urllib.error.HTTPError as e:
            return self.send(404 if e.code == 404 else 502, {"error": "node: %d" % e.code})
        except Exception as e:
            return self.send(502, {"error": "node: %s" % type(e).__name__})
        self.send(404, {"error": "no route"})

    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(min(n, 1 << 22))
        if self.path.split("?")[0] != "/snapshot":
            return self.send(404, {"error": "no route"})
        try:
            hexs = json.loads(raw)["hex"]
            bytes.fromhex(hexs)
        except Exception:
            return self.send(400, {"error": "bad body"})
        out = []
        for u in SNAP_TO:
            try:
                a = call(u + "/p2p/snapshot", {"snapshot": hexs}); out.append(("%s %s" % (a.get("status", "?"), a.get("code", ""))).strip())
            except urllib.error.HTTPError as e:
                out.append("refused %d: %s" % (e.code, e.read(300).decode("utf-8", "replace")))
            except Exception as e:
                out.append(type(e).__name__)
        print(json.dumps({"ev": "snapshot_to_node", "answers": out}), flush=True)
        self.send(200, {"result": "waiting", "answers": out})


if __name__ == "__main__":
    port, NODE = int(sys.argv[1]), sys.argv[2].rstrip("/")
    SNAP_TO = [u.rstrip("/") for u in sys.argv[3:]] or [NODE]
    ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()
