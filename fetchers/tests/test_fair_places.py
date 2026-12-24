"""PROTOCOL.md 3a, Places: one visitor cannot use up a fetcher's places, the other oracles have places of their
own, and a message that a peer had no place for is sent again. The first test runs the real programs."""
import asyncio
import json
import os
import socket
import subprocess
import sys
import threading
import time
import types
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest

from fetchers import wire
from fetchers.tests.helpers import KEYS, PARAMS, PKS, ROOT, body, conf, raw_post

REC = "/oracle/records"
EMPTY = {"records": []}
HOLD = b"POST /submit HTTP/1.1\r\nHost: x\r\nX-Real-IP: %s\r\nContent-Length: 100\r\n\r\n"


def _get_status(port, ip):
    """The HTTP status of GET /status from the visitor ip, or None when the connection was closed."""
    s = socket.create_connection(("127.0.0.1", port), timeout=5)
    try:
        s.sendall(b"GET /status HTTP/1.1\r\nHost: x\r\nX-Real-IP: %s\r\n\r\n" % ip)
        return int(s.recv(64).split()[1])
    except (OSError, IndexError):
        return None
    finally:
        s.close()


@pytest.mark.parametrize("which", ["a", "b", "c"])
def test_one_visitor_does_not_shut_the_others_out(which, tmp_path):
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    path = tmp_path / "conf.json"                              # as fetchers/deploy/start.py sets it up
    path.write_text(json.dumps(conf(tmp_path, 0, listen="127.0.0.1:%d" % port, client_ip_header="X-Real-IP")))
    env = dict(os.environ, PYTHONPATH=os.pathsep.join([ROOT, os.path.join(ROOT, "chain3")]))
    p = subprocess.Popen([sys.executable, "-m", "fetchers." + which, str(path)], cwd=ROOT, env=env,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    stop = threading.Event()

    def hold():                                                # a request whose body never comes, again and again
        while not stop.is_set():
            try:
                with socket.create_connection(("127.0.0.1", port), timeout=5) as s:
                    s.sendall(HOLD % b"203.0.113.5")
                    s.settimeout(25)
                    s.recv(10)
            except OSError:
                pass
            stop.wait(0.05)
    try:
        for _ in range(200):
            try:
                socket.create_connection(("127.0.0.1", port), 1).close()
                break
            except OSError:
                time.sleep(0.1)
        for _ in range(300 if which == "c" else 140):          # one visitor
            threading.Thread(target=hold, daemon=True).start()
        time.sleep(2)
        assert [_get_status(port, b"198.51.100.%d" % i) for i in range(10)] == [200] * 10
        assert _get_status(port, b"203.0.113.5") in (503, None)     # it has had its share
        if which != "c":                                       # C has no oracle list before its first sync
            h = wire.sign_headers(PARAMS, KEYS[1][1], 1, 0, REC, EMPTY)
            assert [raw_post(port, REC, body(EMPTY), h)[0] for _ in range(10)] == [200] * 10
    finally:
        stop.set()
        p.kill()
        p.wait()


# ------------------------------------------------------------------------------- the places

def _oracle(path, header):
    said = wire.head_sender(PARAMS, PKS, 0, path, header)
    return said and said[0]


def _door(**kw):
    return wire.Door(dict({"client_ip_header": "X-Real-IP"}, **kw), _oracle)


def _enter(door, ip, n):
    got = [door.enter("/submit", {"X-Real-IP": ip}.get, "10.0.0.1") for _ in range(n)]
    return [x for x in got if x is not None]


def test_places_are_shared_out():
    door = _door()
    first = _enter(door, "192.0.2.1", 20)
    assert len(first) == wire.VISITOR_EACH
    assert len(_enter(door, "::ffff:192.0.2.1", 1)) == 0       # the same address written another way
    # one IPv6 /48 is one visitor
    assert len(_enter(door, "2001:db8:1::1", 5) + _enter(door, "2001:db8:1:ffff::2", 20)) == wire.VISITOR_EACH
    n = 10
    while door.visitors < wire.VISITOR_PLACES - wire.VISITOR_NEW:
        assert _enter(door, "192.0.2.%d" % n, 20)
        n += 1
    # the last ones go only to visitors that hold none
    late = [len(_enter(door, "198.51.100.%d" % i, 3)) for i in range(wire.VISITOR_NEW + 5)]
    assert late == [1] * wire.VISITOR_NEW + [0] * 5
    # no visitor has a place left; the other oracles still have theirs, each its own
    for frm in (1, 2):
        h = dict(wire.sign_headers(PARAMS, KEYS[frm][1], frm, 0, REC, EMPTY), **{"X-Real-IP": "192.0.2.1"})
        got = [door.enter(REC, h.get, "10.0.0.1") for _ in range(wire.PEER_PLACES + 1)]
        assert [p and p.peer for p in got] == [frm] * wire.PEER_PLACES + [None]
    # who only writes the header, or signs for another route, gets no place of an oracle
    h = wire.sign_headers(PARAMS, KEYS[1][1], 1, 0, REC, EMPTY)
    assert door.enter(REC, {"X-Goose-From": "1", "X-Real-IP": "192.0.2.1"}.get, "10.0.0.1") is None
    assert door.enter("/oracle/answer", h.get, "10.0.0.1") is None
    assert door.enter(REC, dict(h, **{"X-Goose-Body": "00" * 32}).get, "10.0.0.1") is None
    for p in first:
        door.leave(p)
    assert len(_enter(door, "192.0.2.1", 20)) == 1             # back to the last ones: one


def test_everything_is_given_back():
    door = _door()
    h = wire.sign_headers(PARAMS, KEYS[1][1], 1, 0, REC, EMPTY)
    got = _enter(door, "192.0.2.1", 3) + _enter(door, "192.0.2.2", 3) + [door.enter(REC, h.get, "10.0.0.1")]
    for p in got:
        door.leave(p)
    assert door.held == {} and door.visitors == 0


def test_who_a_visitor_is():
    named = {"client_ip_header": "X-Real-IP"}
    assert wire.visitor(named, {"X-Real-IP": "192.0.2.1"}.get, "10.0.0.1") == "192.0.2.1"
    assert wire.visitor(named, {"X-Real-IP": "127.0.0.1"}.get, "10.0.0.1") == "127.0.0.1"
    assert wire.visitor(named, {"X-Real-IP": "junk"}.get, "10.0.0.1") == "10.0.0.1"   # the proxy's own address
    # with no proxy the header is a caller's own word, and loopback (tests, a local proxy) is not counted
    assert wire.visitor({}, {"X-Real-IP": "192.0.2.1"}.get, "10.0.0.1") == "10.0.0.1"
    assert wire.visitor({}, {}.get, "127.0.0.1") is None
    assert len(_enter(_door(max_per_address=2), "192.0.2.1", 9)) == 2
    assert len(_enter(_door(max_per_address=0), "192.0.2.1", 200)) == wire.VISITOR_PLACES - wire.VISITOR_NEW


class _Slow(wire.DeadlineHandler):
    protocol_version = "HTTP/1.1"
    body_deadline = 1.0

    def log_message(self, *a):
        pass

    def do_GET(self):
        self.send_answer(200, {"ip": self.header("X-Real-IP")})

    def do_POST(self):
        self.read_body(int(self.headers["Content-Length"]))
        self.do_GET()


def test_the_threaded_server_gives_places_back():
    srv = wire.BoundedThreadingHTTPServer(("127.0.0.1", 0), _Slow, door=_door())
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    port = srv.server_address[1]
    try:
        held = []
        for _ in range(wire.VISITOR_EACH):
            s = socket.create_connection(("127.0.0.1", port))
            s.sendall(HOLD % b"203.0.113.5")
            held.append(s)
        time.sleep(0.3)
        st, answer = raw_post(port, "/submit", b"{}", {"X-Real-IP": "203.0.113.5"})
        assert st == 503 and "busy" in json.loads(answer)["error"]
        assert _get_status(port, b"192.0.2.9") == 200
        # of a header that comes twice the last one counts: a proxy adds its own after the caller's
        s = socket.create_connection(("127.0.0.1", port), timeout=5)
        s.sendall(b"GET / HTTP/1.1\r\nX-Real-IP: 203.0.113.5\r\nX-Real-IP: 192.0.2.9\r\n\r\n")
        data = b""
        while chunk := s.recv(4096):                           # one request for a connection: it is closed
            data += chunk
        assert b"200" in data.split(b"\r\n")[0] and b"192.0.2.9" in data
        time.sleep(1.2)                                        # the body deadline ends the held ones
        assert _get_status(port, b"203.0.113.5") == 200
        end = time.monotonic() + 3
        while srv.door.held and time.monotonic() < end:
            time.sleep(0.05)
        assert srv.door.held == {} and srv.door.visitors == 0
    finally:
        srv.shutdown()
        srv.server_close()


# ------------------------------------------------------------------------------- sent again

class _Peer:
    """A peer that refuses the first tries: code is the answer to those (None: closed without one)."""

    def __init__(self, code, times):
        self.tries, self.took = 0, []
        peer = self

        class H(BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def do_POST(self):
                raw = self.rfile.read(int(self.headers["Content-Length"]))
                peer.tries += 1
                st = 200
                if peer.tries <= times:
                    if code is None:
                        return
                    st = code
                else:
                    peer.took.append((self.path, json.loads(raw), dict(self.headers)))
                self.send_response(st)
                self.send_header("Content-Length", "0")
                self.end_headers()

        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()
        self.url = "http://127.0.0.1:%d" % self.srv.server_address[1]


@pytest.fixture
def sender():
    """sender(which, url): send(path, obj) of a real fetcher f of that kind to its peer 1, which is at url."""
    ends = []
    yield lambda which, url: _sender(which, url, ends)[0]
    for end in ends:
        end()


def _sender(which, url, ends):
    seat = wire.Seat(PKS, 0, {1: url})
    if which == "a":
        from fetchers.a import fetcher as AF
        f = object.__new__(AF.Fetcher)
        f.params, f.sk, f.seat, f.out = PARAMS, KEYS[0][1], seat, AF.Outbox(0)
        return (lambda path, obj: f.peer_post(1, path, obj)), f
    if which == "b":
        from fetchers.b import net as BN, oracle as BO
        f = object.__new__(BO.Oracle)
        f.params, f.sk, f.seat, f.sender = PARAMS, KEYS[0][1], seat, BN.Sender(0)
        f.stop, f.tick, f.save_records = False, lambda: None, lambda: None
        t = threading.Thread(target=f.tick_loop, daemon=True)
        t.start()
        ends.append(lambda: (setattr(f, "stop", True), t.join()))
        return (lambda path, obj: f.send_peer(1, path, obj)), f
    from fetchers.c.core import Fetcher
    f = object.__new__(Fetcher)
    f.params, f.sk, f.seat, f.tasks = PARAMS, KEYS[0][1], seat, set()
    f.again, f.tick = wire.Resend(), lambda: None
    loop = asyncio.new_event_loop()
    threading.Thread(target=loop.run_forever, daemon=True).start()
    asyncio.run_coroutine_threadsafe(f.tick_loop(), loop)
    ends.append(lambda: loop.call_soon_threadsafe(loop.stop))
    return (lambda path, obj: loop.call_soon_threadsafe(f.send_to, 1, path, obj)), f


def test_b_a_peer_that_does_not_answer_holds_up_only_its_own_messages():
    ends, peer = [], _Peer(None, 0)
    with socket.create_server(("127.0.0.1", 0)) as silent:          # takes connections and says nothing
        _, f = _sender("b", peer.url, ends)
        f.seat = wire.Seat(PKS, 0, {1: "http://127.0.0.1:%d" % silent.getsockname()[1], 2: peer.url})
        for _ in range(20):                                         # more than its threads
            f.send_peer(1, "/oracle/records", {"records": []})
        f.send_peer(2, "/oracle/records", {"records": []})
        try:
            assert _wait(lambda: peer.took, 5)
        finally:
            peer.srv.shutdown()
            for end in ends:
                end()


def _wait(what, seconds=8):
    end = time.monotonic() + seconds
    while not what() and time.monotonic() < end:
        time.sleep(0.05)
    return what()


@pytest.mark.parametrize("code", [503, 502, None])
@pytest.mark.parametrize("which", ["a", "b", "c"])
def test_a_refused_message_is_sent_again(sender, which, code):
    peer = _Peer(code, 2)
    try:
        msg = {"core": "00", "position": 0, "sig": "é"}
        sender(which, peer.url)("/oracle/signature", msg)
        assert _wait(lambda: peer.took)
        path, got, headers = peer.took[0]
        assert (path, got) == ("/oracle/signature", msg)
        h = {k.lower(): v for k, v in headers.items()}
        assert wire.head_sender(PARAMS, PKS, 1, path, lambda n: h.get(n.lower()))[0] == 0
        time.sleep(1.2)
        assert peer.tries == 3                                 # and not once it is taken
    finally:
        peer.srv.shutdown()


@pytest.mark.parametrize("which", ["a", "b", "c"])
def test_a_message_the_peer_judged_is_not_sent_again(sender, which):
    peer = _Peer(403, 9)
    try:
        sender(which, peer.url)("/oracle/signature", {"core": "00"})
        assert _wait(lambda: peer.tries)
        time.sleep(1.2)
        assert peer.tries == 1
    finally:
        peer.srv.shutdown()


def test_the_waiting_list(monkeypatch):
    now = [100.0]
    monkeypatch.setattr(wire, "time", types.SimpleNamespace(monotonic=lambda: now[0]))
    r = wire.Resend()
    msg = lambda path, to=1: r.add(wire.Message("http://%d%s" % (to, path), {}, {}))
    m, tries = msg("/oracle/signature"), 0
    assert r.left() is None
    r.refused(m)
    while r.waiting:                                           # given up after the last wait
        assert r.due() == []
        now[0] += r.left()
        assert r.due() == [m]
        tries += 1
        r.refused(m)
    assert tries == len(wire.RESEND_WAITS) and now[0] - 100 == sum(wire.RESEND_WAITS)
    # an older proposal gives way to a newer one for the same peer, not for another
    old, other = msg("/oracle/proposal"), msg("/oracle/proposal", 2)
    r.refused(old), r.refused(other)
    new = msg("/oracle/proposal")
    r.refused(old)
    r.refused(new)
    now[0] += 60
    assert r.due() == [other, new]
    # a flood of passed-on records has a limit, and does not push out the rest
    for _ in range(wire.RESEND_KEEP + 50):
        r.refused(msg(REC))
    r.refused(m := msg("/oracle/answer"))
    assert len(r.waiting) == wire.RESEND_KEEP + 1
    now[0] += 60
    assert m in r.due()


def test_what_counts_as_refused():
    import urllib.error
    http = lambda code: urllib.error.HTTPError("http://x", code, "", {}, None)
    assert [c for c in (302, 400, 403, 413, 429, 500, 502, 503, 504) if wire.refused(http(c))] == [429, 502, 503]
    assert wire.refused(urllib.error.URLError(ConnectionRefusedError())) and wire.refused(ConnectionResetError())
    assert not wire.refused(TimeoutError()) and not wire.refused(urllib.error.URLError(TimeoutError()))
    assert not wire.refused(wire.TooLarge("x")) and not wire.refused(asyncio.TimeoutError())
