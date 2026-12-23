"""The fetchers' node calls (fetchers/PROTOCOL.md §4) answered from a Rust goosenode of the public
test network: GET /tip, /block/H, /blocks; POST /snapshot. A small local bridge, so the three test
fetchers run unchanged against the real test chain. Not a chain rule; nothing here is trusted: the
fetchers apply every block themselves with the reviewed library.

    python3 rustnode.py LISTEN_PORT NET_ID NODE_URL [SNAPSHOT_URL ...]

NET_ID is the network the block ids are made for (start.py passes its own). NODE_URL is the node the blocks
come from; a finished snapshot goes to every SNAPSHOT_URL (default: NODE_URL) at /p2p/snapshot."""

import json
import os
import sys
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "..", "chain3"))
from goose3 import codec, hashing  # noqa: E402

NODE = ""
NET_ID = ""
SNAP_TO = []
MAX_BLOCKS = 50
MAX_SINGLE = 16          # blocks read one by one per call: well under the burst of 60 reads a node allows
BYTES_PER_BLOCK = 1000   # asked for per block wanted; larger blocks give a shorter list, never an empty one
PAUSE, ASKS = 0.5, 10    # /block/H: up to 10 tries, 4.5 s of pauses; a fetcher waits 8 to 10 s for the answer


def call(url, body=None, timeout=20):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, headers={"Content-Type": "application/json",
                                                          "User-Agent": "goosecoin-fetcher-bridge"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read(1 << 24))


def block_at(h):
    b = call("%s/api/block?height=%d" % (NODE, h))
    hdr = bytes.fromhex(b["header"])
    # the header's prev is bytes 10..42 (01 §5: version u16, height u64, prev bytes[32], ...)
    return {"height": int(b["height"]), "id": b["id"], "prev": hdr[10:42].hex(), "hex": b["block"]}


def block_at_patiently(h):
    """A fetcher walks back past a reorganisation one height at a time, and one refused read sends it back to the
    top. So 429 and 503 are waited out here, or a fork deeper than the node's burst of reads would hold it for good."""
    for left in reversed(range(ASKS)):
        try:
            return block_at(h)
        except urllib.error.HTTPError as e:
            if e.code not in (429, 503) or not left:
                raise
        time.sleep(PAUSE)


def blocks_from(a, n):
    """Up to n blocks from height a on, in one call to the node. Only a 404 (the node is not public and has no
    /p2p/ calls) is answered by reading them one by one: 429 and 503 mean try later, not ask more."""
    if n < 1:
        return []
    try:
        raws = call("%s/p2p/blocks?from=%d&bytes=%d" % (NODE, a, n * BYTES_PER_BLOCK))["blocks"][:n]
    except urllib.error.HTTPError as e:
        if e.code != 404:
            raise
        return blocks_one_by_one(a, min(n, MAX_SINGLE))
    out = []
    for x in raws:
        hb = bytes.fromhex(x)[:codec.HEADER_LEN]
        hdr = codec.decode_header(hb)
        out.append({"height": hdr.height, "id": hashing.H(NET_ID, "block", hb).hex(), "prev": hdr.prev.hex(), "hex": x})
    return out


def blocks_one_by_one(a, n):
    tip = int(call(NODE + "/api/status")["height"])
    out = []
    for h in range(a, min(tip, a + n - 1) + 1):
        try:
            out.append(block_at(h))
        except urllib.error.HTTPError as e:
            if e.code in (429, 503) and out:
                break                        # the node wants a pause: hand over what came so far
            raise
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
                return self.send(200, {"height": int(st["height"]), "id": st["tip"], "time": int(st["time"])})
            if path.startswith("/block/"):
                h = int(path[len("/block/"):])
                if h < 1:
                    return self.send(404, {"error": "no block at that height"})
                return self.send(200, block_at_patiently(h))
            if path == "/blocks":
                a = max(1, int(q.get("from", 1)))
                return self.send(200, {"blocks": blocks_from(a, min(int(q.get("max", MAX_BLOCKS)), MAX_BLOCKS))})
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
    port, NET_ID, NODE = int(sys.argv[1]), sys.argv[2], sys.argv[3].rstrip("/")
    SNAP_TO = [u.rstrip("/") for u in sys.argv[4:]] or [NODE]
    ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()
