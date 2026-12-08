"""What the three fetchers share on the network side (PROTOCOL.md section 3a). Nothing here builds or
checks a snapshot: the bytes of 08 sections 9 and 10 stay each program's own code.

- Signed peer messages: every POST to /oracle/* carries X-Goose-From (the sender's position) and
  X-Goose-Wire, an ML-DSA-44 signature by the sender's oracle key over the route, both positions and the
  body. A message whose signature does not check against the key at that position of the oracle list
  in force is refused and changes nothing.
- Limits: request bodies, downloads and the unpacked user file have a size cap. The threaded servers
  have a cap on threads and on connections per client address, and a deadline for each whole request
  (head, then body), so a client that sends a byte now and then cannot hold a thread.
- The sender of a wallet record: the socket's address, or the address the hosting platform's proxy
  puts in a set header. X-Goose-Sender is read only when the test harness turns it on.
"""
import hashlib
import io
import socket
import ipaddress
import json
import logging
import os
import re
import sys
import threading
import time
import urllib.request
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MAX_SUBMIT_BODY = 64 * 1024              # one record of 08 10.1/10.2 as hex in JSON is a few kB
MAX_ORACLE_BODY = 8 * 1024 * 1024        # a proposal with the records behind its confirms
MAX_TABLES_FILE = 4 * 1024 * 1024
MAX_USER_GZ = 64 * 1024 * 1024
MAX_USER_FILE = 256 * 1024 * 1024        # the real unpacked user file is a few hundred kB
MAX_NODE_ANSWER = 64 * 1024 * 1024     # up to 100 blocks from the fetcher's own node
MAX_THREADS = 128
READ_TIMEOUT = 15                        # seconds a write may block
HEAD_DEADLINE = 10                       # seconds for a whole request line and headers
BODY_DEADLINE = 20                       # seconds for a whole body
# Connections at once from one address (an IPv6 /64 counts as one). 0 turns the cap off. Behind the
# hosting platform's proxy every connection comes from the proxy's address, so a cap there would let
# one slow client shut everyone out: see per_address_cap(). Loopback is never counted (tests, a local proxy).
MAX_PER_ADDRESS = 32                     # more than one fetcher's worker count, so peers on one host are not shut out
MAX_GZ_MEMBERS = 16                      # Kessler's user.gz has one gzip member
TABLES_DEADLINE = 10                     # seconds for a whole tables.xml download; checked between reads, so a stalled read can add up to a socket timeout
USER_GZ_DEADLINE = 60                    # the same for user.gz (fetcher C cuts off exactly; A and B can overshoot by one socket timeout)

ORACLE_ROUTES = ("/oracle/proposal", "/oracle/answer", "/oracle/signature", "/oracle/snapshot",
                 "/oracle/records")


class TooLarge(ValueError):
    pass


# ------------------------------------------------------------------------------- signed peer messages

def canon(obj):
    """The bytes a wire signature covers: the JSON body with sorted keys and no spaces, so that a relay
    that parses and re-encodes the body leaves the signature valid."""
    return json.dumps(obj, sort_keys=True, separators=(",", ":")).encode()


def ctx(params):
    """Not a chain context: the node never sees these signatures."""
    return params.NET_ID.encode("ascii") + b"/fetcher-wire"


def message(params, frm, to, path, obj):
    if not (0 <= frm < 256 and 0 <= to < 256):
        raise ValueError("position out of range")
    return (params.CHAIN_ID + b"fetcher-wire" + bytes([frm, to]) + path.encode("ascii") + b"\n"
            + hashlib.sha3_256(canon(obj)).digest())


def sign_headers(params, sk, frm, to, path, obj):
    from goose3 import crypto
    sig = crypto.sign(sk, message(params, frm, to, path, obj), ctx(params), rnd=os.urandom(32))
    return {"X-Goose-From": str(frm), "X-Goose-Wire": sig.hex()}


def verified_sender(params, keys, own, path, obj, frm_text, sig_text):
    """The position of the oracle that signed this message, or None. keys is the oracle list in force
    as the receiver sees it; own is the receiver's position."""
    from goose3 import crypto
    try:
        frm = int(frm_text)
        sig = bytes.fromhex(sig_text)
    except (TypeError, ValueError):
        return None
    if not (0 <= frm < len(keys)) or frm == own or not (0 <= own < 256):
        return None
    try:
        msg = message(params, frm, own, path, obj)
    except (ValueError, TypeError):
        return None
    return frm if crypto.verify(keys[frm], msg, ctx(params), sig) else None


# ------------------------------------------------------------------------------- limits

def body_limit(path, frm_text=None, peers=None):
    """The body cap for a route. With peers given, an /oracle/* body may be large only when X-Goose-From
    (frm_text) names one of them; the signature is checked after the body is read. Fetcher C passes no
    peers and keeps the old cap."""
    if not path.startswith("/oracle/"):
        return MAX_SUBMIT_BODY
    if peers is None:
        return MAX_ORACLE_BODY
    try:
        return MAX_ORACLE_BODY if int(frm_text) in peers else MAX_SUBMIT_BODY
    except (TypeError, ValueError):
        return MAX_SUBMIT_BODY


def per_address_cap(conf):
    """The cap per address for a fetcher's server: conf["max_per_address"] if set, else off when
    conf names client_ip_header (the socket address is then the proxy's), else MAX_PER_ADDRESS."""
    if "max_per_address" in conf:
        return int(conf["max_per_address"])
    return 0 if conf.get("client_ip_header") else MAX_PER_ADDRESS


def content_length(text, limit):
    """The declared body length, or TooLarge / ValueError when it is missing the mark."""
    n = int(text or 0)
    if n < 0:
        raise ValueError("negative Content-Length")
    if n > limit:
        raise TooLarge("body over %d bytes" % limit)
    return n


def read_capped(f, limit, end=None):
    """Reads a whole response from a file-like object, refusing more than limit bytes. With end (a
    time.monotonic() value), the read stops with TimeoutError once that time has passed: a server that
    sends a byte now and then cannot hold the download for longer. Each read keeps its socket timeout."""
    if end is None:
        data = f.read(limit + 1)
    else:
        buf = bytearray()
        while True:
            if time.monotonic() > end:
                raise TimeoutError("download took too long")
            chunk = f.read1(65536)       # returns what one socket read gives, never waits for more
            if not chunk:
                break
            buf += chunk
            if len(buf) > limit:
                break
        data = bytes(buf)
    if len(data) > limit:
        raise TooLarge("response over %d bytes" % limit)
    return data


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """A 30x answer is not followed: urllib then raises HTTPError with that status."""

    def redirect_request(self, *a, **kw):
        return None


# urlopen without redirects, as fetcher C: a redirect could move a download to another host or off TLS
NO_REDIRECT = urllib.request.build_opener(_NoRedirect)

_ZEROS = re.compile(b"\x00*")
_GZ_STEP = 65536


def gunzip(data, limit=MAX_USER_FILE, max_members=MAX_GZ_MEMBERS):
    """gzip.decompress with a cap on what comes out and on the number of gzip members. Every member is
    read, as gzip.decompress does, and zero bytes between or after members are skipped. The input is
    read through an offset in steps of 64 kB, never copied whole, so the time is linear in its length.
    Any fault is a ValueError."""
    view = memoryview(data)
    out = bytearray()
    pos, members = 0, 0
    while pos < len(view):
        members += 1
        if members > max_members:
            raise ValueError("more than %d gzip members" % max_members)
        d = zlib.decompressobj(16 + zlib.MAX_WBITS)
        while not d.eof:
            if pos >= len(view):
                raise ValueError("gzip data ends early")
            step = view[pos:pos + _GZ_STEP]
            try:
                out += d.decompress(step, limit + 1 - len(out))
            except zlib.error as e:
                raise ValueError("not gzip: %s" % e)
            if len(out) > limit or d.unconsumed_tail:
                raise TooLarge("unpacked file over %d bytes" % limit)
            pos += len(step) - len(d.unused_data)
        pos = _ZEROS.match(data, pos).end()
    return bytes(out)


class _DeadlineIO(io.RawIOBase):
    """The socket under a DeadlineHandler's rfile. Before each read the socket timeout is set to what is
    left of the handler's deadline; afterwards it goes back to the handler's timeout for writes."""

    def __init__(self, handler):
        self.h = handler

    def readable(self):
        return True

    def readinto(self, b):
        left = self.h.deadline - time.monotonic()
        if left <= 0:
            raise socket.timeout("request deadline passed")
        sock = self.h.connection
        sock.settimeout(left)
        try:
            return sock.recv_into(b)
        finally:
            sock.settimeout(self.h.timeout)


class DeadlineHandler(BaseHTTPRequestHandler):
    """A request handler with a deadline for the whole head (head_deadline seconds from when the server
    starts waiting for it) and for the whole body (body_deadline seconds from read_body). A client that
    misses one is dropped: http.server closes the connection on TimeoutError."""
    timeout = READ_TIMEOUT
    head_deadline = HEAD_DEADLINE
    body_deadline = BODY_DEADLINE
    deadline = 0.0

    def setup(self):
        super().setup()
        self.rfile.close()
        self.rfile = io.BufferedReader(_DeadlineIO(self))

    def handle_one_request(self):
        self.deadline = time.monotonic() + self.head_deadline
        super().handle_one_request()

    def read_body(self, n):
        self.deadline = time.monotonic() + self.body_deadline
        return self.rfile.read(n) if n else b""


def _addr_key(client_address):
    """The address counted by the per-address cap: None (not counted) for loopback or a non-IP peer."""
    try:
        ip = ipaddress.ip_address(client_address[0])
    except (TypeError, ValueError, IndexError):
        return None
    if ip.version == 6 and ip.ipv4_mapped:
        ip = ip.ipv4_mapped
    if ip.is_loopback:
        return None
    if ip.version == 6:
        return str(ipaddress.ip_network((ip, 64), strict=False))
    return str(ip)


class BoundedThreadingHTTPServer(ThreadingHTTPServer):
    """A ThreadingHTTPServer with at most max_threads connections at once and at most max_per_address
    from one address; one more is closed at once."""
    daemon_threads = True
    max_threads = MAX_THREADS
    max_per_address = MAX_PER_ADDRESS

    def __init__(self, *a, max_threads=None, max_per_address=None, **kw):
        super().__init__(*a, **kw)
        if max_threads is not None:
            self.max_threads = max_threads
        if max_per_address is not None:
            self.max_per_address = max_per_address
        self._slots = threading.BoundedSemaphore(self.max_threads)
        self._per_lock = threading.Lock()
        self._per = {}

    def _take(self, key):
        if key is None or not self.max_per_address:
            return True
        with self._per_lock:
            if self._per.get(key, 0) >= self.max_per_address:
                return False
            self._per[key] = self._per.get(key, 0) + 1
            return True

    def _give(self, key):
        if key is None or not self.max_per_address:
            return
        with self._per_lock:
            left = self._per.get(key, 0) - 1
            if left > 0:
                self._per[key] = left
            else:
                self._per.pop(key, None)

    def process_request(self, request, client_address):
        key = _addr_key(client_address)
        if not self._take(key):
            self.shutdown_request(request)
            return
        if not self._slots.acquire(blocking=False):
            self._give(key)
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except Exception:
            self._slots.release()
            self._give(key)
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self._slots.release()
            self._give(_addr_key(client_address))

    def handle_error(self, request, client_address):
        """A client that hangs up mid-reply is routine: one debug line, no stack trace. Anything else is unchanged."""
        exc = sys.exc_info()[1]
        if isinstance(exc, (BrokenPipeError, ConnectionResetError, ConnectionAbortedError)):
            logging.getLogger("goose.fetcher").debug("client %s hung up: %s", client_address[0], type(exc).__name__)
            return
        super().handle_error(request, client_address)


# ------------------------------------------------------------------------------- the sender of a record

def _ip(text):
    try:
        return str(ipaddress.ip_address(text.strip()))
    except (AttributeError, ValueError):
        return None


def client_address(conf, header, peer):
    """08 10.3 Limits: the address a wallet record came from. header(name) reads a request header.
    conf["trust_sender_header"] (test harness only) lets X-Goose-Sender name the address;
    conf["client_ip_header"] names the header the hosting platform's proxy sets (Railway: X-Real-IP;
    for X-Forwarded-For the right-most entry, the one the proxy added, is used). Anything that is not an
    IP address is ignored, so a caller can never pick a label such as oracle:1."""
    if conf.get("trust_sender_header"):
        v = _ip(header("X-Goose-Sender") or "")
        if v:
            return v
    name = conf.get("client_ip_header")
    if name:
        raw = header(name) or ""
        v = _ip(raw.split(",")[-1])
        if v:
            return v
    return _ip(peer or "") or "unknown"
