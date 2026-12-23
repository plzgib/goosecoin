"""PROTOCOL.md 3a on all three fetchers: when the head shows who sent a peer message, that is checked before the
body is decoded; any other body is decoded first, which cannot cost much, and only a few large bodies are worked on
at once. Messages of a fetcher of an earlier version (no X-Goose-Body, body not in canonical form) are still taken."""
import asyncio
import json
import os
import socket
import struct
import threading
import time
import types

import pytest

from fetchers import wire
from fetchers.tests.helpers import KEYS, PARAMS, PKS, conf, raw_post

REC = "/oracle/records"
LARGE = {"records": [{"type": "keep", "hex": "00" * 3778}] * 40}           # about 300 kB
EMPTY_OBJECTS = b"[" + b"{}," * 2700000 + b"{}]"                           # 8 MB, 2.7 million parts


class Front:
    """The HTTP front of a real fetcher at position 0, with the door its program gives it; got: (route, sender)."""

    def __init__(self, which, tmp):
        self.which, self.got = which, []
        c = conf(tmp, 0, client_ip_header="X-Real-IP")
        if which == "c":
            from fetchers.c.core import Fetcher
            from fetchers.c.net import Server
            loop = asyncio.new_event_loop()
            threading.Thread(target=loop.run_forever, daemon=True).start()

            async def start():
                f = Fetcher(c)
                f.started = True
                f.on_records = lambda obj, frm: self.got.append((obj, frm))
                srv = Server(f.handle, wire.Door(c, f.head_peer), lambda: f.peers)
                await srv.start("127.0.0.1", 0)
                return srv
            srv = asyncio.run_coroutine_threadsafe(start(), loop).result(20)
            self.door, self.port = srv.door, srv.srv.sockets[0].getsockname()[1]
            self.end = lambda: loop.call_soon_threadsafe(loop.stop)
            return
        if which == "a":
            from fetchers.a import fetcher as mod
            f = mod.FET = mod.Fetcher(c)
            f.put = lambda kind, obj, pk: self.got.append((obj, PKS.index(pk)))
            handler = mod.Handler
        else:
            import fetchers.b.__main__ as mod
            f = mod.ORACLE = mod.Oracle(c)
            f.post_in = lambda kind, obj, pk: self.got.append((obj, PKS.index(pk)))
            handler = mod.H
        srv = wire.BoundedThreadingHTTPServer(("127.0.0.1", 0), handler, max_per_address=0,
                                              door=wire.Door(c, f.head_peer))
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        self.door, self.port, self.end = srv.door, srv.server_address[1], srv.shutdown

    def post(self, raw, headers, ip="192.0.2.1"):
        try:
            st = raw_post(self.port, REC, raw, dict(headers, **{"X-Real-IP": ip}))[0]
        except OSError:                                        # closed before the whole body was sent
            st = None
        time.sleep(0.05)                                       # C hands the message on with call_soon
        return st

    def hold(self, headers, n, ip):
        """A request whose body of n bytes does not come."""
        s = socket.create_connection(("127.0.0.1", self.port), timeout=5)
        h = dict(headers, **{"X-Real-IP": ip, "Content-Length": n})
        s.sendall(("POST %s HTTP/1.1\r\n" % REC + "".join("%s: %s\r\n" % kv for kv in h.items()) + "\r\n").encode())
        time.sleep(0.2)
        return s


@pytest.fixture(params=["a", "b", "c"])
def front(request, tmp_path):
    f = Front(request.param, tmp_path)
    yield f
    f.end()


def signed(obj, frm=1):
    return wire.sign_headers(PARAMS, KEYS[frm][1], frm, 0, REC, obj)


def old(headers):
    """The headers a fetcher of an earlier version sends."""
    return {k: v for k, v in headers.items() if k != "X-Goose-Body"}


@pytest.fixture
def decoded(monkeypatch):
    """The sizes of the bodies over 64 kB that were decoded."""
    sizes, loads = [], json.loads

    def counting(raw, *a, **kw):
        if len(raw) > wire.MAX_SUBMIT_BODY:
            sizes.append(len(raw))
        return loads(raw, *a, **kw)
    monkeypatch.setattr(json, "loads", counting)
    return sizes


def test_a_body_of_too_many_parts_is_not_decoded(front, decoded):
    junk = {"X-Goose-From": "1", "X-Goose-Wire": "00" * 2420}
    assert front.post(EMPTY_OBJECTS, junk) in (400, 403)
    assert front.post(EMPTY_OBJECTS, dict(junk, **{"X-Goose-Body": "11" * 32})) in (400, 403)
    assert front.post(EMPTY_OBJECTS, {}) in (413, None)        # one that names no peer is not even read
    assert decoded == [] and front.got == []


def test_peers_of_both_versions_are_heard(front):
    raw, h = wire.canon(LARGE), signed(LARGE)
    assert front.post(raw, h) == 200
    assert front.post(json.dumps(LARGE).encode(), old(h)) == 200          # as an earlier version sends it
    assert front.post(json.dumps(LARGE, indent=1).encode(), h) == 200     # encoded again on the way
    assert front.got == [(LARGE, 1)] * 3
    # another body under a true head, another receiver, a key that is not the sender's
    other = {"records": LARGE["records"][:20]}
    assert front.post(wire.canon(other), h) == 403
    assert front.post(raw, wire.sign_headers(PARAMS, KEYS[1][1], 1, 2, REC, LARGE)) == 403
    assert front.post(raw, dict(h, **{"X-Goose-From": "2"})) == 403
    assert front.post(b"not JSON", h) == 400
    assert len(front.got) == 3


def test_few_large_bodies_at_once(front):
    raw, h, n = wire.canon(LARGE), signed(LARGE), 1000000
    junk = {"X-Goose-From": "1", "X-Goose-Wire": "00"}
    held = [front.hold(junk, n, "192.0.2.1")]
    try:
        # a second one without a signed head has to wait, whoever sends it; a small one does not
        assert front.post(b" " * 100000, junk, "192.0.2.2") in (503, None)
        small = {"records": []}
        assert front.post(json.dumps(small).encode(), old(signed(small)), "192.0.2.2") == 200
        # the peers' own are apart from that, and from each other
        assert front.post(raw, h, "192.0.2.3") == 200
        held += [front.hold(h, n, "192.0.2.3") for _ in range(wire.LARGE_EACH)]
        assert front.post(raw, h, "192.0.2.3") in (503, None)
        assert front.post(raw, signed(LARGE, 2), "192.0.2.4") == 200
    finally:
        for s in held:
            s.close()
    end = time.monotonic() + 5
    while (front.door.held or any(front.door.large_bodies.values())) and time.monotonic() < end:
        time.sleep(0.05)
    assert front.door.held == {} and not any(front.door.large_bodies.values()) and front.door.visitors == 0
    assert front.post(raw, h) == 200


def test_the_programs_messages_need_no_decoding_first(decoded):
    """What Message sends is byte for byte what sign_headers signed."""
    obj = {"b": [1, "é"], "a": {"z": 1, "y": None}, "records": LARGE["records"]}
    m = wire.Message("http://x" + REC, obj, signed(obj))
    header = m.headers.get
    assert wire.open_message(PARAMS, PKS, 0, REC, m.body, header) == (1, obj) and len(decoded) == 1
    with pytest.raises(ValueError):
        wire.open_message(PARAMS, PKS, 0, REC, EMPTY_OBJECTS, header)
    assert len(decoded) == 1


def test_what_is_checked_before_a_body_is_decoded(monkeypatch):
    """The order of the steps: "sender" is a signature check, "hash" the hash of the body as it came."""
    from goose3 import crypto
    raw, h, steps = wire.canon(LARGE), signed(LARGE), []

    def noting(step, f, when=lambda *a: True):
        def g(*a, **kw):
            if when(*a):
                steps.append(step)
            return f(*a, **kw)
        return g
    monkeypatch.setattr(crypto, "verify", noting("sender", crypto.verify))
    monkeypatch.setattr(json, "loads", noting("decode", json.loads))
    monkeypatch.setattr(wire, "hashlib", types.SimpleNamespace(
        sha3_256=noting("hash", wire.hashlib.sha3_256, lambda b: b is raw)))

    def order(headers):
        steps.clear()
        return wire.open_message(PARAMS, PKS, 0, REC, raw, headers.get)[0], list(steps)
    assert order(h) == (1, ["sender", "hash", "decode"])
    # a head that shows no oracle's signature: the body is decoded before the one check that can tell
    assert order(old(h)) == (1, ["decode", "sender"])
    junk = {"X-Goose-From": "1", "X-Goose-Wire": "00" * 2420}
    assert order(junk) == (None, ["decode", "sender"])
    assert order(dict(junk, **{"X-Goose-Body": "11" * 32})) == (None, ["sender", "decode", "sender"])


def test_c_keeps_no_record_that_was_not_checked(monkeypatch):
    from fetchers.c import recs
    from goose3 import crypto
    from goose3 import records as R
    monkeypatch.setattr(recs, "_intern", {})
    head = struct.pack("<BBI32sQ", 1, 1, 7, b"\x11" * 32, 5)
    for _ in range(50):
        junk = recs.get_rec("request", head + os.urandom(R.REQUEST_LEN - 47) + b"\x00")
        assert not junk.valid(PARAMS)
    assert recs._intern == {}
    pk, sk = crypto.wallet_keys(b"\x05" * 32)
    raw = R.sign_keep(PARAMS, 7, crypto.address_of(pk), 5, pk, sk).encode()
    good = recs.get_rec("keep", raw)
    assert recs._intern == {} and good.valid(PARAMS)
    assert recs.get_rec("keep", raw) is good                   # one that checked is not checked again
