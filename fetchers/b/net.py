"""HTTP helpers: one-way sends, GETs, the clock."""
import collections
import json
import threading

from .. import wire
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor


class Clock:
    """PROTOCOL.md section 2: now = v0 + (real - r0) * scale + skew."""

    def __init__(self, v0, r0, scale, skew=0.0):
        self.v0, self.r0, self.scale, self.skew = v0, r0, scale, skew

    @classmethod
    def from_conf(cls, c):
        return cls(c["v0"], c["r0"], c["scale"], c.get("skew", 0.0))

    def now(self):
        return self.v0 + (time.time() - self.r0) * self.scale + self.skew

    def real(self, vseconds):
        return vseconds / self.scale


def request(method, url, body=None, headers=None, timeout=8, limit=wire.MAX_ORACLE_BODY, deadline=None):
    """(status, headers dict with lowercase keys, bytes) or None when nothing came back, when the
    answer is longer than limit bytes, or when the whole answer, status line and headers included,
    was not there deadline seconds after the call (timeout when not given).
    Redirects are not followed: a 30x answer comes back as its status."""
    req = urllib.request.Request(url, data=body, method=method, headers=headers or {})
    end = time.monotonic() + (timeout if deadline is None else deadline)
    try:
        with wire.open_until(req, timeout, end) as r:
            return r.status, {k.lower(): v for k, v in r.headers.items()}, wire.read_capped(r, limit, end)
    except urllib.error.HTTPError as e:
        try:
            data = wire.read_capped(e, 64 * 1024, end)
        except Exception:
            data = b""
        return e.code, {k.lower(): v for k, v in e.headers.items()}, data
    except Exception:
        return None


def get_json(url, timeout=8):
    r = request("GET", url, timeout=timeout, limit=wire.MAX_NODE_ANSWER)
    if r is None or r[0] != 200:
        return None
    try:
        return json.loads(r[2])
    except Exception:
        return None


class Sender:
    """One-way POSTs on worker threads: nothing waits for an answer. Each target has threads of its own, so one that
    does not answer holds up only its own messages. A message to an oracle (post_peer) that did not get in is sent
    again a few times; resend() is called now and then for that."""

    def __init__(self, own_position, workers=8):
        self.pos = own_position
        self.pools = collections.defaultdict(lambda: ThreadPoolExecutor(max_workers=workers))
        self.again = wire.Resend()

    def post(self, url, obj, timeout=10, headers=None):
        data = json.dumps(obj).encode()
        hdr = {"Content-Type": "application/json", "X-Goose-From": str(self.pos)}
        hdr.update(headers or {})
        self.pools[url].submit(request, "POST", url, data, hdr, timeout)

    def post_peer(self, m):
        self.pools[m.address].submit(self._deliver, self.again.add(m))

    def _deliver(self, m, timeout=10):
        end = time.monotonic() + timeout
        try:
            if not m.ready():
                return
            req = urllib.request.Request(m.url, data=m.body, method="POST", headers=m.headers)
            with wire.open_until(req, timeout, end) as r:
                wire.read_capped(r, 65536, end)
        except Exception as e:
            if wire.refused(e):
                self.again.refused(m)

    def resend(self):
        for m in self.again.due():
            self.pools[m.address].submit(self._deliver, m)
