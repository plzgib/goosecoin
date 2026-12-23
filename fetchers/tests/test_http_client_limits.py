"""The fetchers' HTTP clients cannot be frozen, held for ever or sent elsewhere by a bad answer:
C refuses a negative chunk size and gives up on a send nobody reads, A and B cut an answer that takes too
long (headers and chunk-size lines included, over https too), A's sends to peers do not follow a redirect.
And a slow peer still gets C's whole message."""
import asyncio
import os
import socket
import ssl
import subprocess
import sys
import threading
import time
import types
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest

from fetchers.a import fetcher as fetcher_a
from fetchers.b import net as net_b
from fetchers.c import core as core_c
from fetchers.c import net as net_c
from fetchers.tests import throwaway_cert

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def _raw_server(answer, tls=None):
    """A listener that reads one request and runs answer(conn). Returns (port, socket). tls: (cert file, key
    file) for an https one."""
    if tls:
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(*tls)
    srv = socket.socket()
    srv.bind(("127.0.0.1", 0))
    srv.listen(4)

    def run():
        while True:
            try:
                c, _ = srv.accept()
            except OSError:
                return
            try:
                c.settimeout(2)
                if tls:
                    c = ctx.wrap_socket(c, server_side=True)
                c.recv(4096)
                answer(c)
            except OSError:
                pass
            finally:
                c.close()
    threading.Thread(target=run, daemon=True).start()
    return srv.getsockname()[1], srv


# --------------------------------------------------------------------------------------- fetcher C

_C_CLIENT = """
import asyncio, sys
from fetchers.c import net
try:
    asyncio.run(net.http("GET", sys.argv[1], timeout=5))
except Exception as e:
    print(type(e).__name__)
"""


def _run_c_client(url):
    """C's client in its own process, so that a frozen loop is cut by the time limit and not by a hang."""
    env = dict(os.environ, PYTHONPATH=os.pathsep.join([ROOT, os.path.join(ROOT, "chain3")]))
    return subprocess.run([sys.executable, "-c", _C_CLIENT, url], env=env, capture_output=True, text=True,
                          timeout=60)


@pytest.mark.parametrize("size", [b"-6", b"-1", b"-0x10"])
def test_c_refuses_a_negative_chunk_size_instead_of_looping(size):
    def answer(c):
        c.sendall(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n" + size + b"\r\nabc\r\n0\r\n\r\n")
    port, srv = _raw_server(answer)
    try:
        try:
            r = _run_c_client("http://127.0.0.1:%d/" % port)
        except subprocess.TimeoutExpired:
            pytest.fail("fetcher C's client froze on a negative chunk size")
        assert r.stdout.strip() == "OSError", r.stdout + r.stderr
    finally:
        srv.close()


@pytest.fixture
def c_sends(monkeypatch):
    """The transports of C's client, made so that a send waits for the peer on every system: left alone,
    Windows takes a message of any size at once, and no send would ever wait there."""
    made = []
    real = asyncio.open_connection

    async def keep(*a, **kw):
        r, w = await real(*a, **kw)
        w.get_extra_info("socket").setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF,
                                              0 if sys.platform == "win32" else 65536)
        made.append(w.transport)
        return r, w
    monkeypatch.setattr(asyncio, "open_connection", keep)
    return made


def test_c_gives_up_on_a_send_that_nobody_reads(c_sends):
    done = threading.Event()
    port, srv = _raw_server(lambda c: done.wait(6))            # takes the request and never reads the rest
    try:
        t0 = time.monotonic()
        with pytest.raises(asyncio.TimeoutError):
            asyncio.run(net_c.http("POST", "http://127.0.0.1:%d/" % port, body=b"x" * (16 << 20), timeout=1))
        assert time.monotonic() - t0 < 4
    finally:
        done.set()
        srv.close()


def test_c_drops_the_socket_of_a_send_that_nobody_reads(c_sends):
    done = threading.Event()
    port, srv = _raw_server(lambda c: done.wait(10))           # holds the connection open, reads no more

    async def run():
        with pytest.raises(asyncio.TimeoutError):
            await net_c.http("POST", "http://127.0.0.1:%d/" % port, body=b"x" * (16 << 20), timeout=1)
        await asyncio.sleep(0.2)                               # the loop runs on, as the fetcher's does
        return c_sends[0].get_write_buffer_size(), c_sends[0].get_extra_info("socket").fileno()
    try:
        assert asyncio.run(run()) == (0, -1)                   # nothing kept in memory, the socket is closed
    finally:
        done.set()
        srv.close()


def test_c_a_slow_peer_still_gets_the_whole_message(c_sends, tmp_path, monkeypatch):
    """8 MB, the most a peer accepts, read steadily in 10 s: every fetcher allows a body at least 15 s."""
    tls = throwaway_cert.make(tmp_path)
    monkeypatch.setenv("SSL_CERT_FILE", tls[0])
    size, whole = 8 << 20, []

    def answer(c):
        c.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 65536)
        t0, n, tail = time.monotonic(), 0, b""
        while tail != b'"}':
            b = c.recv(65536)
            if not b:
                return                                         # cut off
            n, tail = n + len(b), (tail + b)[-2:]
            time.sleep(max(0, t0 + 10 * n / size - time.monotonic()))
        whole.append(isinstance(c, ssl.SSLSocket))
        c.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
    servers = {"http": _raw_server(answer), "https": _raw_server(answer, tls)}

    async def run():
        me = types.SimpleNamespace(position=1)
        await asyncio.gather(*(core_c.Fetcher._post(me, "%s://127.0.0.1:%d/" % (scheme, port), {"x": "a" * size})
                               for scheme, (port, _) in servers.items()))
    try:
        asyncio.run(run())
        end = time.monotonic() + 5
        while len(whole) < 2 and time.monotonic() < end:
            time.sleep(0.05)
        assert sorted(whole) == [False, True]                  # over http and over https
    finally:
        for _, srv in servers.values():
            srv.close()


def test_c_still_joins_chunks():
    def answer(c):
        c.sendall(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n")
    port, srv = _raw_server(answer)
    try:
        assert asyncio.run(net_c.http("GET", "http://127.0.0.1:%d/" % port, timeout=2))[2] == b"abcde"
    finally:
        srv.close()


# --------------------------------------------------------------------------------------- fetcher B

@pytest.mark.parametrize("status", [200, 500])
def test_b_cuts_an_answer_that_takes_longer_than_the_timeout(status):
    def answer(c):
        c.sendall(("HTTP/1.1 %d X\r\nContent-Length: 1000\r\n\r\n" % status).encode())
        for _ in range(25):                                    # a byte every 0.2 s: the socket never times out
            time.sleep(0.2)
            c.sendall(b"x")
    port, srv = _raw_server(answer)
    try:
        t0 = time.monotonic()
        r = net_b.request("GET", "http://127.0.0.1:%d/" % port, timeout=1)
        took = time.monotonic() - t0
        if status == 200:
            assert r is None                                   # nothing usable came back
        else:
            assert r[0] == 500 and len(r[2]) < 1000            # the status counts, the cut-off body does not
        assert took < 3
    finally:
        srv.close()


def _drip(first, byte, count):
    """An answer that starts with first and then sends byte every 0.2 s, count times."""
    def answer(c):
        c.sendall(first)
        for _ in range(count):
            time.sleep(0.2)
            c.sendall(byte)
    return answer


_DRIPS = pytest.mark.parametrize("first, byte", [
    (b"HTTP/1.1 200 OK\r\n", b"X"),                                          # a header line, a byte at a time
    (b"HTTP/1.1 2", b"0"),                                                    # the status line itself
    (b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n", b"0"),        # a chunk-size line
])


@_DRIPS
def test_b_cuts_a_drip_in_the_headers_or_a_chunk_size_line(first, byte):
    port, srv = _raw_server(_drip(first, byte, 40))
    try:
        t0 = time.monotonic()
        assert net_b.request("GET", "http://127.0.0.1:%d/" % port, timeout=1) is None
        assert time.monotonic() - t0 < 3
    finally:
        srv.close()


def test_b_reads_a_chunked_answer():
    def answer(c):
        c.sendall(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n")
    port, srv = _raw_server(answer)
    try:
        assert net_b.request("GET", "http://127.0.0.1:%d/" % port, timeout=2)[::2] == (200, b"abcde")
    finally:
        srv.close()


def test_b_a_quick_answer_still_comes_back():
    def answer(c):
        c.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
    port, srv = _raw_server(answer)
    try:
        assert net_b.request("GET", "http://127.0.0.1:%d/" % port, timeout=1)[::2] == (200, b"ok")
    finally:
        srv.close()


_TLS_CLIENT = """
import sys, time
from fetchers.a import fetcher
from fetchers.b import net
def get(url, deadline):
    if sys.argv[1] == "a":
        return fetcher._get(url, timeout=5, deadline=deadline)[0]
    r = net.request("GET", url, timeout=5, deadline=deadline)
    return r and r[2]
print(get(sys.argv[2], 5))
t0 = time.monotonic()
try:
    r = get(sys.argv[3], 1)
except OSError:
    r = None
print(r, time.monotonic() - t0 < 4)
"""


@pytest.mark.parametrize("fetcher", ["a", "b"])
def test_a_and_b_cut_a_header_drip_over_https_too(fetcher, tmp_path):
    """In its own process: the client reads which certificates to trust when it is imported."""
    tls = throwaway_cert.make(tmp_path)
    quick, srv1 = _raw_server(lambda c: c.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"), tls)
    slow, srv2 = _raw_server(_drip(b"HTTP/1.1 200 OK\r\n", b"X", 40), tls)
    env = dict(os.environ, PYTHONPATH=os.pathsep.join([ROOT, os.path.join(ROOT, "chain3")]), SSL_CERT_FILE=tls[0])
    try:
        r = subprocess.run([sys.executable, "-c", _TLS_CLIENT, fetcher, "https://127.0.0.1:%d/" % quick,
                            "https://127.0.0.1:%d/" % slow], env=env, capture_output=True, text=True, timeout=60)
        assert r.stdout.split("\n") == ["b'ok'", "None True", ""], r.stdout + r.stderr
    finally:
        srv1.close()
        srv2.close()


# --------------------------------------------------------------------------------------- fetcher A

@_DRIPS
def test_a_cuts_a_drip_in_the_headers_or_a_chunk_size_line(first, byte):
    port, srv = _raw_server(_drip(first, byte, 40))
    try:
        t0 = time.monotonic()
        with pytest.raises(OSError):
            fetcher_a._get("http://127.0.0.1:%d/" % port, timeout=5, deadline=1)
        assert time.monotonic() - t0 < 3
    finally:
        srv.close()


def test_a_still_gives_up_on_a_silent_server_after_the_socket_timeout():
    done = threading.Event()

    def answer(c):
        c.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc")
        done.wait(8)
    port, srv = _raw_server(answer)
    try:
        t0 = time.monotonic()
        with pytest.raises(OSError):
            fetcher_a._get("http://127.0.0.1:%d/" % port, timeout=1, deadline=30)
        assert time.monotonic() - t0 < 4
    finally:
        done.set()
        srv.close()


def test_a_a_quick_answer_still_comes_back():
    def answer(c):
        c.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nLast-Modified: x\r\n\r\nok")
    port, srv = _raw_server(answer)
    try:
        data, headers = fetcher_a._get("http://127.0.0.1:%d/" % port, timeout=2, deadline=2)
        assert (data, headers.get("Last-Modified")) == (b"ok", "x")
    finally:
        srv.close()


def test_a_outbox_does_not_follow_a_redirect():
    seen = []

    class H(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def do_POST(self):
            self.rfile.read(int(self.headers.get("Content-Length", 0)))
            seen.append(self.path)
            self.send_response(302)
            self.send_header("Location", "/moved")
            self.send_header("Content-Length", "0")
            self.end_headers()

        def do_GET(self):
            seen.append(self.path)
            self.send_response(200)
            self.send_header("Content-Length", "0")
            self.end_headers()

    srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    try:
        fetcher_a.Outbox(0).post(1, "http://127.0.0.1:%d/start" % srv.server_address[1], {"x": 1})
        end = time.monotonic() + 5
        while "/start" not in seen and time.monotonic() < end:
            time.sleep(0.05)
        time.sleep(0.5)                                        # time enough to follow it, were it followed
        assert seen == ["/start"]
    finally:
        srv.shutdown()
