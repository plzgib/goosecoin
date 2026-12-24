"""PROTOCOL.md 3a on all three fetchers: only a message signed by an oracle of the list reaches the
program, the sender of a wallet record is an address and never a label the caller picks, bodies and
downloads have a size cap, and the threaded servers have a cap on threads."""
import asyncio
import gzip
import json
import os
import socket
import threading
import time
import types

import pytest

from fetchers.tests.helpers import KEYS, PARAMS, PKS, body, raw_post

from fetchers import wire

PROPOSAL = {"export_time": 1800014400, "t": 1, "core": "00", "sig": "00", "b_hash": "00", "records": []}


# ------------------------------------------------------------------------------- the helper itself

def test_signature_checks_route_positions_and_body():
    path = "/oracle/proposal"
    h = wire.sign_headers(PARAMS, KEYS[1][1], 1, 0, path, PROPOSAL)
    ok = lambda obj=PROPOSAL, frm=h["X-Goose-From"], sig=h["X-Goose-Wire"], own=0, p=path: \
        wire.verified_sender(PARAMS, PKS, own, p, obj, frm, sig)
    assert ok() == 1
    # the relay may parse and re-encode the body: the signature still holds
    assert ok(obj=json.loads(json.dumps(PROPOSAL, indent=2))) == 1
    assert ok(obj=dict(PROPOSAL, t=2)) is None                 # body changed
    assert ok(frm="2") is None                                 # another sender named
    assert ok(own=2) is None                                   # meant for another oracle
    assert ok(p="/oracle/answer") is None                      # another route
    assert ok(sig=None) is None and ok(sig="zz") is None and ok(frm=None) is None
    assert ok(frm="0") is None                                 # never the receiver itself
    assert ok(frm="7") is None                                 # not a position of the list


def test_gunzip_matches_gzip_and_has_a_cap():
    data = b"<users>" + b"<user/>" * 1000 + b"</users>"
    two = gzip.compress(data) + b"\x00\x00" + gzip.compress(b"tail")
    assert wire.gunzip(two) == gzip.decompress(two)
    assert wire.gunzip(b"") == b""
    bomb = gzip.compress(bytes(50 * 1024 * 1024))             # 50 MB of zeros in about 50 kB
    with pytest.raises(wire.TooLarge):
        wire.gunzip(bomb, limit=1024 * 1024)
    with pytest.raises(ValueError):
        wire.gunzip(gzip.compress(data)[:-10])
    with pytest.raises(ValueError):
        wire.gunzip(b"not gzip at all")


def test_the_user_file_cap_leaves_room_to_grow():
    with open(os.path.join(os.path.dirname(__file__), "..", "testnet", "data", "users-2026-11-30.xml"), "rb") as f:
        real = f.read()
    assert wire.gunzip(gzip.compress(real * 40, 1)) == real * 40
    with pytest.raises(wire.TooLarge):
        wire.gunzip(gzip.compress(real * 60, 1))
    assert wire.MAX_USER_GZ <= wire.MAX_USER_FILE


def test_gunzip_is_linear_and_caps_members():
    one = gzip.compress(b"<users/>")
    # one real member then 40,000 empty ones: refused at once, not read in quadratic time
    t = time.monotonic()
    with pytest.raises(ValueError):
        wire.gunzip(one + gzip.compress(b"") * 40000)
    assert time.monotonic() - t < 0.5
    # up to the cap, many members read as gzip.decompress reads them
    many = b"".join(gzip.compress(b"part %d;" % i) + b"\x00" * i for i in range(wire.MAX_GZ_MEMBERS))
    assert wire.gunzip(many) == gzip.decompress(many)
    with pytest.raises(ValueError):
        wire.gunzip(many + one)
    # a member much longer than one read step, and zero bytes after it
    big = bytes(range(256)) * 4000
    assert wire.gunzip(gzip.compress(big, 0) + bytes(100000)) == big


def test_content_length():
    assert wire.content_length(None, 10) == 0 and wire.content_length("10", 10) == 10
    for bad in ("-1", "11", "x"):
        with pytest.raises(ValueError):
            wire.content_length(bad, 10)


def test_client_address_is_never_a_label():
    hdr = {"X-Goose-Sender": "oracle:1", "X-Real-IP": "203.0.113.5",
           "X-Forwarded-For": "1.2.3.4, 198.51.100.7"}
    get = hdr.get
    assert wire.client_address({}, get, "10.0.0.1") == "10.0.0.1"
    assert wire.client_address({"trust_sender_header": True}, get, "10.0.0.1") == "10.0.0.1"
    assert wire.client_address({"trust_sender_header": True}, {"X-Goose-Sender": "192.0.2.9"}.get,
                               "10.0.0.1") == "192.0.2.9"
    assert wire.client_address({"client_ip_header": "X-Real-IP"}, get, "10.0.0.1") == "203.0.113.5"
    assert wire.client_address({"client_ip_header": "X-Forwarded-For"}, get, "10.0.0.1") == "198.51.100.7"
    assert wire.client_address({"client_ip_header": "X-Real-IP"}, {"X-Real-IP": "oracle:1"}.get,
                               "10.0.0.1") == "10.0.0.1"


def test_bounded_server_keeps_threads_flat():
    from http.server import BaseHTTPRequestHandler

    class H(BaseHTTPRequestHandler):
        timeout = 2

        def log_message(self, *a):
            pass

        def do_POST(self):
            self.rfile.read(int(self.headers["Content-Length"]))
            self.send_response(200)
            self.end_headers()

    class S(wire.BoundedThreadingHTTPServer):
        max_threads = 16

    srv = S(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    port = srv.server_address[1]
    before = threading.active_count()
    socks = []
    for _ in range(200):
        s = socket.create_connection(("127.0.0.1", port))
        s.sendall(b"POST / HTTP/1.1\r\nContent-Length: 2000000000\r\n\r\nabc")
        socks.append(s)
    time.sleep(0.5)
    assert threading.active_count() - before <= 16
    for s in socks:
        s.close()
    time.sleep(2.5)                                            # the stalled reads time out
    assert raw_post(port, "/", b"{}")[0] == 200
    srv.shutdown()


# ------------------------------------------------------------------------------- slow clients (#222)

class _Quick(wire.DeadlineHandler):
    protocol_version = "HTTP/1.1"
    head_deadline = body_deadline = 1.5

    def log_message(self, *a):
        pass

    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"ok")

    def do_POST(self):
        self.read_body(int(self.headers["Content-Length"]))
        self.do_GET()


def _status(s):
    """The status line the server sent on s, or b"" when it closed the connection without an answer."""
    try:
        return s.recv(64).split(b"\r\n")[0]
    except OSError:
        return b""


def _get(port):
    s = socket.create_connection(("127.0.0.1", port), timeout=3)
    try:
        s.sendall(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        return _status(s)
    except OSError:
        return b""
    finally:
        s.close()


def _drip(port, first, more, stop, every=0.4):
    """A client that sends first, then more every few tenths of a second (well inside READ_TIMEOUT)."""
    s = socket.create_connection(("127.0.0.1", port))
    s.sendall(first)

    def run():
        try:
            while not stop.wait(every):
                s.sendall(more)
        except OSError:
            pass
    threading.Thread(target=run, daemon=True).start()
    return s


def test_slow_clients_are_dropped_by_the_whole_request_deadline():
    # the review's proof: 4 slots, 4 clients each sending one header line now and then
    srv = wire.BoundedThreadingHTTPServer(("127.0.0.1", 0), _Quick, max_threads=4)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    port = srv.server_address[1]
    stop = threading.Event()
    try:
        slow = [_drip(port, b"GET / HTTP/1.1\r\n", b"X-Slow: 1\r\n", stop) for _ in range(4)]
        time.sleep(0.3)
        assert _get(port) == b""                               # every slot is held
        time.sleep(2.0)                                        # past the head deadline
        assert _get(port) == b"HTTP/1.1 200 OK"
        for s in slow:
            s.settimeout(1)
            assert _status(s) == b""                           # dropped without an answer
        # a body sent one byte at a time is dropped by the body deadline
        t0 = time.monotonic()
        s = _drip(port, b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 100\r\n\r\n", b"x", stop)
        s.settimeout(4)
        assert _status(s) == b"" and time.monotonic() - t0 < 3
    finally:
        stop.set()
        srv.shutdown()
        srv.server_close()


def test_connections_per_address_are_capped():
    srv = wire.BoundedThreadingHTTPServer(("127.0.0.1", 0), _Quick, max_per_address=2)
    ips = ["192.0.2.7", "192.0.2.7", "192.0.2.7", "192.0.2.8", "127.0.0.1", "2001:db8::1", "2001:db8::2",
           "2001:db8::3"]
    pairs = [socket.socketpair() for _ in ips]
    try:
        for (a, _), ip in zip(pairs, ips):
            srv.process_request(a, (ip, 1000))
        for i, (_, b) in enumerate(pairs):
            b.settimeout(0.1)
            if i in (2, 7):                                    # a third from one address (or one /64)
                assert b.recv(1) == b""
            else:                                              # still open, waiting for a request
                with pytest.raises(socket.timeout):
                    b.recv(1)
        deadline = time.monotonic() + 8                        # the head deadline drops the rest
        while srv._per and time.monotonic() < deadline:
            time.sleep(0.1)
        assert srv._per == {}
    finally:
        for a, b in pairs:
            b.close()
        srv.server_close()


def test_oracle_body_cap_and_per_address_cap_from_conf():
    peers = {1: "", 2: ""}
    assert wire.body_limit("/oracle/proposal", "1", peers) == wire.MAX_ORACLE_BODY
    for frm in (None, "", "x", "0", "9", "-1"):
        assert wire.body_limit("/oracle/proposal", frm, peers) == wire.MAX_SUBMIT_BODY
    assert wire.body_limit("/oracle/other", "1", peers) == wire.MAX_SUBMIT_BODY
    assert wire.body_limit("/submit", "1", peers) == wire.MAX_SUBMIT_BODY
    assert wire.per_address_cap({}) == wire.MAX_PER_ADDRESS
    assert wire.per_address_cap({"client_ip_header": "X-Real-IP"}) == 0  # behind the proxy
    assert wire.per_address_cap({"client_ip_header": "X-Real-IP", "max_per_address": 32}) == 32


# ------------------------------------------------------------------------------- the three front doors

class Seen:
    def __init__(self):
        self.msgs, self.senders = [], []


def _cases(post, seen):
    path = "/oracle/proposal"
    b = body(PROPOSAL)
    good = wire.sign_headers(PARAMS, KEYS[1][1], 1, 0, path, PROPOSAL)
    # a stranger who only writes the header
    assert post(path, b, {"X-Goose-From": "1"})[0] == 403
    # a signature by position 1 presented as position 2
    assert post(path, b, dict(good, **{"X-Goose-From": "2"}))[0] == 403
    # a message signed for oracle 2, sent to oracle 0
    assert post(path, b, wire.sign_headers(PARAMS, KEYS[1][1], 1, 2, path, PROPOSAL))[0] == 403
    # a body changed after signing
    assert post(path, body(dict(PROPOSAL, t=5)), good)[0] == 403
    assert seen.msgs == []
    # the real thing
    assert post(path, b, good)[0] == 200
    assert seen.msgs == [("proposal", 1)]
    # a wallet that names itself oracle:1 is counted as its own address
    st, _ = post("/submit", body({"type": "request", "hex": "00"}), {"X-Goose-Sender": "oracle:1"})
    assert st == 200 and seen.senders and not any(str(s).startswith("oracle:") for s in seen.senders)
    # bodies over the cap
    st, _ = post("/submit", b"{}", {}, length=wire.MAX_SUBMIT_BODY + 1)
    assert st in (413, None)
    st, _ = post(path, b"{}", {}, length=-1)
    assert st in (413, None)
    # a large /oracle/* body is refused before it is read unless X-Goose-From names a peer
    assert post(path, b"{}", {"X-Goose-From": "9"}, length=wire.MAX_SUBMIT_BODY + 1)[0] in (413, None)
    # a peer's body over that size gets past the size check (it fails on its content, 400 or 403, not on its size)
    big = b" " * (wire.MAX_SUBMIT_BODY + 100)
    assert post(path, big, {"X-Goose-From": "1"})[0] in (400, 403)


SEAT = wire.Seat(PKS, 0, {1: "", 2: ""})


def _serve(handler):
    srv = wire.BoundedThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    port = srv.server_address[1]
    return srv, lambda path, b, h, length=None: raw_post(port, path, b, h, length)


def test_fetcher_a_front_door():
    from fetchers.a import fetcher as AF
    seen = Seen()

    def submit(kind, raw, sender, wait=None):
        seen.senders.append(sender)
        return "taken", ""

    AF.FET = types.SimpleNamespace(
        conf={}, params=PARAMS, seat=SEAT, peers=SEAT.peers,
        put=lambda name, obj, pk: seen.msgs.append((name, PKS.index(pk))), status=lambda: {},
        store=types.SimpleNamespace(submit=submit))
    srv, post = _serve(AF.Handler)
    try:
        _cases(post, seen)
    finally:
        srv.shutdown()


def test_fetcher_b_front_door():
    import fetchers.b.__main__ as BM
    seen = Seen()

    def submit(kind, raw, sender, wait=None):
        seen.senders.append(sender)
        return {"result": "taken", "reason": ""}

    BM.ORACLE = types.SimpleNamespace(
        conf={}, params=PARAMS, seat=SEAT, peers=SEAT.peers,
        post_in=lambda kind, msg, pk: seen.msgs.append((kind, PKS.index(pk))), status=lambda: {},
        store=types.SimpleNamespace(submit=submit))
    srv, post = _serve(BM.H)
    try:
        _cases(post, seen)
    finally:
        srv.shutdown()


def test_fetcher_c_front_door():
    from fetchers.c.core import Fetcher
    from fetchers.c.net import Server
    seen = Seen()
    f = object.__new__(Fetcher)
    f.conf, f.params, f.seat, f.started, f.follow_list = {}, PARAMS, SEAT, True, lambda: None
    f.on_proposal = lambda obj, frm: seen.msgs.append(("proposal", frm))
    f.on_answer = lambda obj, frm: seen.msgs.append(("answer", frm))
    f.on_records = lambda obj, frm: seen.msgs.append(("records", frm))

    def submit(kind, raw, sender):
        seen.senders.append(sender)
        fut = asyncio.get_event_loop().create_future()
        fut.set_result({"result": "taken", "reason": ""})
        return fut

    f.store = types.SimpleNamespace(submit=submit)
    loop = asyncio.new_event_loop()
    threading.Thread(target=loop.run_forever, daemon=True).start()
    srv = Server(f.handle, peers=lambda: f.peers)
    asyncio.run_coroutine_threadsafe(srv.start("127.0.0.1", 0), loop).result(5)
    port = srv.srv.sockets[0].getsockname()[1]

    def post(path, b, h, length=None):
        r = raw_post(port, path, b, h, length)
        time.sleep(0.05)                                       # C hands the message on with call_soon
        return r

    path = "/oracle/proposal"
    try:
        good = wire.sign_headers(PARAMS, KEYS[1][1], 1, 0, path, PROPOSAL)
        assert post(path, body(PROPOSAL), {"X-Goose-From": "1"})[0] == 403
        assert post(path, body(PROPOSAL), dict(good, **{"X-Goose-From": "2"}))[0] == 403
        assert post(path, body(dict(PROPOSAL, t=5)), good)[0] == 403
        assert seen.msgs == []
        assert post(path, body(PROPOSAL), good)[0] == 200
        assert seen.msgs == [("proposal", 1)]
        ans = {"export_time": 1, "t": 1, "core": "00", "user_ids": [], "records": []}
        assert post("/oracle/answer", body(ans), {"X-Goose-From": "2"})[0] == 403
        assert post("/oracle/answer", body(ans),
                    wire.sign_headers(PARAMS, KEYS[2][1], 2, 0, "/oracle/answer", ans))[0] == 200
        assert seen.msgs[-1] == ("answer", 2)
        st, _ = post("/submit", body({"type": "request", "hex": "00"}), {"X-Goose-Sender": "oracle:1"})
        assert st == 200 and seen.senders == ["127.0.0.1"]
        assert post("/submit", b"{}", {}, length=wire.MAX_SUBMIT_BODY + 1)[0] is None
    finally:
        loop.call_soon_threadsafe(loop.stop)


def test_hung_up_client_is_quiet(capsys):
    server = wire.BoundedThreadingHTTPServer.__new__(wire.BoundedThreadingHTTPServer)
    try:
        raise BrokenPipeError(32, "Broken pipe")
    except BrokenPipeError:
        server.handle_error(None, ("127.0.0.1", 1))
    assert capsys.readouterr().err == ""
    try:
        raise ValueError("real bug")
    except ValueError:
        server.handle_error(None, ("127.0.0.1", 1))
    assert "ValueError" in capsys.readouterr().err


# ------------------------------------------------------------------------------- downloads of A and B

def _kessler(handler_body):
    """A tiny local server; handler_body(handler) answers every GET."""
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

    class H(BaseHTTPRequestHandler):
        def do_GET(self):
            handler_body(self)

        def log_message(self, *a):
            pass

    srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
    srv.daemon_threads = True
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, "http://127.0.0.1:%d" % srv.server_address[1]


def _redirect(h):
    if h.path == "/elsewhere":
        h.send_response(200)
        h.send_header("Content-Length", "2")
        h.end_headers()
        h.wfile.write(b"ok")
        return
    h.send_response(302)
    h.send_header("Location", "/elsewhere")
    h.send_header("Content-Length", "0")
    h.end_headers()


def _drip_body(h):
    h.send_response(200)
    h.send_header("Content-Length", "40")
    h.end_headers()
    try:
        for _ in range(40):
            h.wfile.write(b"x")
            h.wfile.flush()
            time.sleep(0.3)
    except OSError:
        pass


def test_a_and_b_do_not_follow_redirects():
    from fetchers.a import fetcher as AF
    from fetchers.b import net as BN
    srv, url = _kessler(_redirect)
    try:
        assert AF._get(url + "/elsewhere")[0] == b"ok"
        with pytest.raises(Exception):
            AF._get(url + "/stats/tables.xml")
        assert BN.request("GET", url + "/elsewhere", deadline=5)[0] == 200
        st, hd, _ = BN.request("GET", url + "/stats/tables.xml", deadline=5)
        assert st == 302 and hd["location"] == "/elsewhere"
    finally:
        srv.shutdown()


def test_a_and_b_have_a_whole_download_deadline():
    from fetchers.a import fetcher as AF
    from fetchers.b import net as BN
    srv, url = _kessler(_drip_body)
    try:
        t = time.monotonic()
        with pytest.raises(TimeoutError):
            AF._get(url + "/stats/user.gz", timeout=5, deadline=1)
        assert time.monotonic() - t < 3
        t = time.monotonic()
        assert BN.request("GET", url + "/stats/user.gz", timeout=5, deadline=1) is None
        assert time.monotonic() - t < 3
        # the deadlines A and B use are C's
        assert wire.TABLES_DEADLINE == 10 and wire.USER_GZ_DEADLINE == 60
    finally:
        srv.shutdown()
