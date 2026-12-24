"""What the three fetchers share on the network side (PROTOCOL.md section 3a). Nothing here builds or
checks a snapshot: the bytes of 08 sections 9 and 10 stay each program's own code.

- Signed peer messages: every POST to /oracle/* carries X-Goose-From (the sender's position) and
  X-Goose-Wire, an ML-DSA-44 signature by the sender's oracle key over the route, both positions and the
  body. A message whose signature does not check against the key at that position of the oracle list
  in force is refused and changes nothing. X-Goose-Body carries the hash of the body, so that the head
  alone shows who sent the message. One that a peer had no place for is sent again a few times.
- Who is who after a change of the oracle list: positions come from the list in force on the chain, and
  the numbers of the config only say whose address is whose (Seats, place). What a fetcher knows about
  the list in force is one Seat; whatever outlasts a message remembers the oracle's key, not its position.
- Limits: request bodies, downloads and the unpacked user file have a size cap. The threaded servers
  have a cap on threads and on connections per client address, and a deadline for each whole request
  (head, then body), so a client that sends a byte now and then cannot hold a thread. Once its head is
  read, a request needs one of the server's places (Door): each visitor may hold a few, and each of the
  other oracles has places of its own.
- The sender of a wallet record: the socket's address, or the address the hosting platform's proxy
  puts in a set header. X-Goose-Sender is read only when the test harness turns it on.
"""
import functools
import hashlib
import heapq
import http.client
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
import urllib.error
import urllib.request
import zlib
from collections import namedtuple
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MAX_SUBMIT_BODY = 64 * 1024              # one record of 08 10.1/10.2 as hex in JSON is a few kB
MAX_ORACLE_BODY = 8 * 1024 * 1024        # any message between oracles
LARGE_EACH = 2                           # /oracle/* bodies over MAX_SUBMIT_BODY at once from each other oracle
LARGE_OTHER = 1                          # the same from everyone whose head does not show an oracle's signature
MAX_PARTS = 50000                        # lists, objects and commas in a peer message; a full one has under 20,000
# The user IDs one answer names, and so the records one message brings: at most a request (15 kB as hex when it
# carries an agreement) and a keep record (8 kB) for each, about 3 MB beside the largest core. More go in parts.
PART_USERS = 128
MAX_TABLES_FILE = 4 * 1024 * 1024
MAX_USER_GZ = 64 * 1024 * 1024
MAX_USER_FILE = 256 * 1024 * 1024        # the real unpacked user file is a few hundred kB
MAX_NODE_ANSWER = 64 * 1024 * 1024     # up to 100 blocks from the fetcher's own node
MAX_THREADS = 192                        # the places below, and 64 connections whose head is still arriving
VISITOR_PLACES = 96                      # requests at once from everyone who is not another oracle
VISITOR_EACH = 8                         # of those, from one visitor: an IPv4 address or an IPv6 /48 (08 10.3)
VISITOR_NEW = 24                         # the last of them go only to a visitor that holds none
PEER_PLACES = 16                         # requests at once from each other oracle, apart from the visitors'
READ_TIMEOUT = 15                        # seconds a write may block
HEAD_DEADLINE = 10                       # seconds for a whole request line and headers
BODY_DEADLINE = 20                       # seconds for a whole body
# Connections at once from one address (an IPv6 /64 counts as one). 0 turns the cap off. Behind the
# hosting platform's proxy every connection comes from the proxy's address, so a cap there would let
# one slow client shut everyone out: see per_address_cap(); the Door then counts by the address the proxy
# names. Loopback is never counted (tests, a local proxy).
MAX_PER_ADDRESS = 32                     # more than one fetcher's worker count, so peers on one host are not shut out
MAX_GZ_MEMBERS = 16                      # Kessler's user.gz has one gzip member
TABLES_DEADLINE = 10                     # seconds for a whole tables.xml answer; connecting has its own timeout
USER_GZ_DEADLINE = 60                    # the same for user.gz

REFUSED = (429, 502, 503)                # no place, now: the message was not taken
RESEND_WAITS = (0.5, 1, 2, 4, 8, 8)      # seconds before each new try of a refused message, then it is given up
RESEND_KEEP = 300                        # with so many waiting, a refused message of passed-on records is not kept

KEPT_SENDERS = KEPT_UIDS = 1000          # senders, and user IDs of each, counted for the abuse report
KEPT_SIGS = 64                           # cores with a signature of one oracle
KEPT_FINISHED = 64                       # finished snapshots

ORACLE_ROUTES = ("/oracle/proposal", "/oracle/answer", "/oracle/signature", "/oracle/snapshot",
                 "/oracle/records")


BUSY = {"error": "busy: too many requests at once, try again"}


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


def message(params, keys, frm, to, path, digest):
    """What a wire signature signs; digest is the SHA3-256 of canon(body), keys the oracle list whose positions frm
    and to are. A list other than the launch list is part of it, so that no message of one list counts under another,
    where the same positions can name other oracles."""
    if not (0 <= frm < 256 and 0 <= to < 256):
        raise ValueError("position out of range")
    later = b"" if tuple(keys) == tuple(params.ORACLE_KEYS) else hashlib.sha3_256(b"".join(keys)).digest()
    return params.CHAIN_ID + b"fetcher-wire" + bytes([frm, to]) + path.encode("ascii") + b"\n" + digest + later


def sign_headers(params, sk, frm, to, path, obj, keys=None):
    """keys: the oracle list in force as the sender sees it (None: the launch list)."""
    from goose3 import crypto
    keys = params.ORACLE_KEYS if keys is None else keys
    digest = hashlib.sha3_256(canon(obj)).digest()
    sig = crypto.sign(sk, message(params, keys, frm, to, path, digest), ctx(params), rnd=os.urandom(32))
    return {"X-Goose-From": str(frm), "X-Goose-Wire": sig.hex(), "X-Goose-Body": digest.hex()}


def verified_sender(params, keys, own, path, obj, frm_text, sig_text):
    """The position of the oracle that signed this message, or None. keys is the oracle list in force
    as the receiver sees it; own is the receiver's position, None when its key is not in that list."""
    try:
        digest = hashlib.sha3_256(canon(obj)).digest()
    except (ValueError, TypeError):
        return None
    return _signer(params, keys, own, path, digest, frm_text, sig_text)


def head_sender(params, keys, own, path, header):
    """(position, SHA3-256 of the body) when the head of a request shows by itself that an oracle of the list
    signed it, else None. header(name) reads a request header. The body still has to be compared: open_message."""
    try:
        digest = bytes.fromhex(header("X-Goose-Body") or "")
    except ValueError:
        return None
    if path not in ORACLE_ROUTES or len(digest) != 32:
        return None
    frm = _signer(params, keys, own, path, digest, header("X-Goose-From"), header("X-Goose-Wire"))
    return None if frm is None else (frm, digest)


def open_message(params, keys, own, path, raw, header):
    """(position of the sender, decoded body) of a POST to /oracle/*, or (None, None) when no oracle of the list
    signed it; ValueError when it is not JSON of a peer message. With a head that shows the sender and a body
    that is byte for byte what was signed, nothing is decoded before the sender is known. Every other body is
    decoded before its signature is checked, whoever sent it: an earlier version sends no X-Goose-Body, a relay
    may encode the body again. MAX_PARTS and Door.large keep that cheap: what decoding costs goes by the number
    of parts, and few large bodies are worked on at once."""
    if sum(raw.count(c) for c in (b",", b"[", b"{")) > MAX_PARTS:
        raise ValueError("more than %d parts in a peer message" % MAX_PARTS)
    said = head_sender(params, keys, own, path, header)
    if said and hashlib.sha3_256(raw).digest() == said[1]:
        return said[0], json.loads(raw)
    obj = json.loads(raw)
    frm = verified_sender(params, keys, own, path, obj, header("X-Goose-From"), header("X-Goose-Wire"))
    return (None, None) if frm is None else (frm, obj)


def _signer(params, keys, own, path, digest, frm_text, sig_text):
    from goose3 import crypto
    try:
        frm = int(frm_text)
        sig = bytes.fromhex(sig_text)
        if own is None or not (0 <= frm < len(keys)) or frm == own:
            return None
        msg = message(params, keys, frm, own, path, digest)
    except (TypeError, ValueError):
        return None
    return frm if crypto.verify(keys[frm], msg, ctx(params), sig) else None


def refused(e):
    """Whether e, the error of a POST, says that the message did not get in: the peer (or the proxy in front of
    it) had no place, closed the connection, or is not there. Not after a timeout: the peer may have it."""
    if isinstance(e, urllib.error.HTTPError):
        return e.code in REFUSED
    if isinstance(e, urllib.error.URLError):
        e = e.reason
    return isinstance(e, OSError) and not isinstance(e, TimeoutError)


class Message:
    """One POST to another oracle. The body is sent as it was signed: canon(obj)."""

    def __init__(self, url, obj, headers):
        self.url, self.body = url, canon(obj)
        self.headers = {"Content-Type": "application/json", **headers}
        self.tries, self.number = 0, 0

    def ready(self):
        """Asked before every try: whether the message may still go out."""
        return True


class PeerMessage(Message):
    """A message to the oracle at position j, signed for the wire (PROTOCOL.md 3a). me is the fetcher that sends:
    its params, its key sk and its seat, the oracle list in force. The message can wait for its turn or for another
    try while that list changes. Then it names old positions, and it is a part of a turn that is over, so it is given
    up. Only records belong to no turn: they are signed again, for the oracle that is at the same address now."""

    def __init__(self, me, j, path, obj):
        self.me, self.path, self.seat = me, path, me.seat
        self.address = self.seat.peers[j]
        super().__init__(self.address + path, obj,
                         sign_headers(me.params, me.sk, self.seat.pos, j, path, obj, self.seat.keys))

    def ready(self):
        seat = self.me.seat
        if seat.keys != self.seat.keys:
            j = next((j for j, url in seat.peers.items() if url == self.address), None)
            if j is None or self.path != "/oracle/records":
                return False
            self.headers.update(sign_headers(self.me.params, self.me.sk, seat.pos, j, self.path, json.loads(self.body),
                                             seat.keys))
            self.seat = seat
        return True


class Resend:
    """The messages a peer refused, each waiting for its next try (RESEND_WAITS). The program that sends calls
    add() for every message it makes, refused() for one that did not get in, and due() now and then for those
    to send again. A proposal gives way to a newer one for the same peer."""

    def __init__(self):
        self.lock = threading.Lock()
        self.number, self.newest, self.waiting = 0, {}, []

    def add(self, m):
        with self.lock:
            self.number += 1
            m.number = self.newest[m.url] = self.number
        return m

    def _stale(self, m):
        return m.url.endswith("/oracle/proposal") and self.newest.get(m.url) != m.number

    def refused(self, m):
        with self.lock:
            if m.tries >= len(RESEND_WAITS) or len(m.body) > MAX_ORACLE_BODY or self._stale(m) \
                    or (len(self.waiting) >= RESEND_KEEP and m.url.endswith("/oracle/records")):
                return
            m.tries += 1
            heapq.heappush(self.waiting, (time.monotonic() + RESEND_WAITS[m.tries - 1], m.number, m))

    def due(self):
        out = []
        with self.lock:
            while self.waiting and self.waiting[0][0] <= time.monotonic():
                m = heapq.heappop(self.waiting)[2]
                if not self._stale(m):
                    out.append(m)
        return out

    def left(self):
        """Seconds until due() has something, or None when nothing waits."""
        with self.lock:
            return max(0.0, self.waiting[0][0] - time.monotonic()) if self.waiting else None


# ------------------------------------------------------------------------------- what stays in memory

def note_uid(seen, sender, uid):
    """Counts a user ID for its sender in the abuse report (PROTOCOL.md 8); seen is a defaultdict(set)."""
    if (sender in seen or len(seen) < KEPT_SENDERS) and len(seen[sender]) < KEPT_UIDS:
        seen[sender].add(uid)


def keep_newest(d, n):
    """Drops the oldest entries of a dict until n are left."""
    for k in list(d)[:-n]:
        del d[k]


def keep_sig(sigs, core, pk, sig):
    """Adds a signature to sigs, core -> {oracle key: signature}. Each oracle has its own KEPT_SIGS places, so the
    signatures of one never push out another's."""
    sigs[core] = {**sigs.pop(core, {}), pk: sig}               # the newest comes last
    for c in [c for c, by in sigs.items() if pk in by][:-KEPT_SIGS]:
        del sigs[c][pk]
        if not sigs[c]:
            del sigs[c]


# ------------------------------------------------------------------------------- the oracle list in force

class Seats:
    """The number of every oracle key, which is how a config names this fetcher and its peers. At launch it
    is the key's position. The chain keeps its list in ascending key order, so a new key can move the other
    two to other positions; a number stays with its key, and a new key takes the number of the key it
    replaces (new keys that come in together take the free numbers in ascending order). A chain copy tells
    it every block it applies and every cut, so every fetcher finds the same numbers, also after a restart."""

    def __init__(self, keys):
        self.changes = [(-1, tuple(keys))]       # (height of the block, the keys by number after it)

    @property
    def keys(self):
        return self.changes[-1][1]

    def block(self, h, keys):
        """Block h was applied; keys is the list that signs at the height after it."""
        was = self.keys
        new = sorted(k for k in keys if k not in was)
        if new:
            self.changes.append((h, tuple(k if k in keys else new.pop(0) for k in was)))

    def cut(self, h):
        """The blocks above h were taken back."""
        while self.changes[-1][0] > h:
            self.changes.pop()


class Seat(namedtuple("Seat", "keys pos peers")):
    """The oracle list in force, a fetcher's own position in it (None: its key is not in it) and {position: address}
    of the others. It is replaced as a whole, so that no thread mixes the positions of two lists."""

    def peer(self, pk):
        """The position of the other oracle with key pk, or None when there is none in this list."""
        return next((j for j in self.peers if self.keys[j] == pk), None)

    def signer(self, params, path, header):
        """The key of the other oracle that signed the head of a request, or None (Door)."""
        said = head_sender(params, self.keys, self.pos, path, header)
        return self.keys[said[0]] if said and said[0] in self.peers else None


def place(seats, sci, h, pk, conf):
    """Where the fetcher with key pk stands in the oracle list that signs at height h: (its Seat, one line for
    the operator). Without a position there are no peers either: nothing it could send would be taken."""
    _, keys = sci.oracles_at(h)
    if pk not in keys:
        n = sci.next_oracles
        when = "height %d, where the waiting list takes over" % n[2] if n is not None and pk in n[1] \
            else "a list that names it is in force"
        return Seat(keys, None, {}), "this fetcher's key is not in the oracle list: it signs nothing until " + when
    urls = {int(j): url for j, url in conf.get("peers", {}).items()}
    numbers = [seats.keys.index(k) for k in keys]
    pos = keys.index(pk)
    peers = {i: urls[j] for i, j in enumerate(numbers) if i != pos and j in urls}
    line = "this fetcher's key is at position %d of the oracle list" % pos
    if numbers[pos] != int(conf["position"]):
        line += ", but its number is %d and the config says %s: the peers' addresses may be wrong" % (
            numbers[pos], conf["position"])
    return Seat(keys, pos, peers), line


# ------------------------------------------------------------------------------- limits

def body_limit(path, frm_text, peers):
    """The body cap for a route. An /oracle/* body may be large only when X-Goose-From (frm_text) names one of
    peers. How many large ones there may be at once is up to Door.large()."""
    if path not in ORACLE_ROUTES:
        return MAX_SUBMIT_BODY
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


class _AnswerIO(io.RawIOBase):
    """What an answer is read from: before each socket read the socket timeout is set to what is left
    until end (at most the request's own timeout), so the status line, the headers, a chunk-size line
    and the body all count."""

    def __init__(self, sock, end):
        self.raw, self.sock, self.end = sock.makefile("rb", buffering=0), sock, end
        self.idle = sock.gettimeout()

    def readable(self):
        return True

    def readinto(self, b):
        left = self.end - time.monotonic()
        if left <= 0:
            raise socket.timeout("answer took too long")
        self.sock.settimeout(left if self.idle is None else min(left, self.idle))
        return self.raw.readinto(b)

    def close(self):
        try:
            self.raw.close()
        finally:
            super().close()


class _AnswerSource:
    """Stands in for the socket given to http.client's response: its makefile reads under the deadline."""

    def __init__(self, sock, end):
        self.sock, self.end = sock, end

    def makefile(self, *a, **kw):
        return io.BufferedReader(_AnswerIO(self.sock, self.end))


class _DeadlineResponse(http.client.HTTPResponse):
    def __init__(self, sock, end, **kw):
        super().__init__(_AnswerSource(sock, end), **kw)


def _connection(cls, end):
    """Makes cls connections (for AbstractHTTPHandler.do_open) whose answers are read until end."""
    def make(*a, **kw):
        conn = cls(*a, **kw)
        conn.response_class = functools.partial(_DeadlineResponse, end=end)
        return conn
    return make


class _HTTPHandler(urllib.request.HTTPHandler):
    def http_open(self, req):
        return self.do_open(_connection(http.client.HTTPConnection, req.end), req)


class _HTTPSHandler(urllib.request.HTTPSHandler):
    def https_open(self, req):
        return self.do_open(_connection(http.client.HTTPSConnection, req.end), req, context=self._context)


_DEADLINE = urllib.request.build_opener(_NoRedirect, _HTTPHandler, _HTTPSHandler)


def open_until(req, timeout, end):
    """NO_REDIRECT.open for a urllib Request, with every read of the answer, the status line and headers
    included, cut off at end (a time.monotonic() value). Connecting and sending keep timeout."""
    req.end = end
    return _DEADLINE.open(req, timeout=timeout)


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


class Place:
    """What a request holds while it is worked on. peer is the key of the oracle that signed its head, or None."""

    def __init__(self, key, peer):
        self.key, self.peer = key, peer
        self.large = False


class Door:
    """Shares a server's places out, once the head of a request shows who sent it. The other oracles have
    PEER_PLACES each, which nobody else can take. Everyone else shares VISITOR_PLACES: conf["max_per_address"]
    (default VISITOR_EACH, 0 for no limit) for one visitor, and the last VISITOR_NEW only for one that holds none.
    oracle(path, header) gives the key of the peer that signed a head (Seat.signer), or None. A place is counted for
    the key: after a change of the oracle list a new oracle does not find those of the one before it taken."""

    def __init__(self, conf, oracle):
        self.conf, self.oracle = conf, oracle
        self.each = int(conf.get("max_per_address", VISITOR_EACH))
        self.lock = threading.Lock()
        self.held, self.visitors = {}, 0
        self.large_bodies = {}             # peer, or None for everyone else -> large bodies being worked on

    def enter(self, path, header, address):
        """The request's Place, to be given back with leave(), or None when there is none for it."""
        try:
            peer = self.oracle(path, header)
        except Exception:
            peer = None
        key = visitor(self.conf, header, address) if peer is None else ("oracle", peer)
        with self.lock:
            n = 0 if key is None else self.held.get(key, 0)
            if peer is not None:
                if n >= PEER_PLACES:
                    return None
            elif (self.each and n >= self.each) or self.visitors >= VISITOR_PLACES - (VISITOR_NEW if n else 0):
                return None
            else:
                self.visitors += 1
            if key is not None:
                self.held[key] = n + 1
        return Place(key, peer)

    def large(self, place, n):
        """Whether a body of n bytes may be read now for the request at place. One over MAX_SUBMIT_BODY counts
        until leave(): LARGE_EACH at once for each oracle that signed the head, LARGE_OTHER for all the rest."""
        if n <= MAX_SUBMIT_BODY:
            return True
        with self.lock:
            now = self.large_bodies.get(place.peer, 0)
            if now >= (LARGE_OTHER if place.peer is None else LARGE_EACH):
                return False
            self.large_bodies[place.peer] = now + 1
            place.large = True
        return True

    def leave(self, place):
        with self.lock:
            if place.large:
                self.large_bodies[place.peer] -= 1
            if place.peer is None:
                self.visitors -= 1
            if place.key is not None:
                self.held[place.key] -= 1
                if not self.held[place.key]:
                    del self.held[place.key]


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
    misses one is dropped: http.server closes the connection on TimeoutError. One request for a connection:
    an idle one would keep its thread from others. With a door on the server, a request without a place is
    answered 503."""
    timeout = READ_TIMEOUT
    head_deadline = HEAD_DEADLINE
    body_deadline = BODY_DEADLINE
    deadline = 0.0
    place = None

    def setup(self):
        super().setup()
        self.rfile.close()
        self.rfile = io.BufferedReader(_DeadlineIO(self))

    def handle_one_request(self):
        self.deadline = time.monotonic() + self.head_deadline
        super().handle_one_request()

    def header(self, name):
        """A request header; of one that comes more than once, the last: a proxy adds its own after the caller's."""
        return (self.headers.get_all(name) or [None])[-1]

    def parse_request(self):
        if not super().parse_request():
            return False
        self.close_connection = True
        door = getattr(self.server, "door", None)
        if door is None:
            return True
        self.place = door.enter(self.path.split("?")[0], self.header, self.client_address[0])
        if self.place is None:
            self.send_answer(503, BUSY)
        return self.place is not None

    def finish(self):
        try:
            super().finish()
        finally:
            if self.place is not None:
                self.server.door.leave(self.place)

    def send_answer(self, code, obj):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def room_for(self, n):
        """Whether the door lets a body of n bytes in now (Door.large)."""
        return self.place is None or self.server.door.large(self.place, n)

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
    from one address; one more is closed at once. door, if given, shares out the places of the requests."""
    daemon_threads = True
    request_queue_size = 128
    max_threads = MAX_THREADS
    max_per_address = MAX_PER_ADDRESS

    def __init__(self, *a, max_threads=None, max_per_address=None, door=None, **kw):
        super().__init__(*a, **kw)
        self.door = door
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
        try:
            super().handle_error(request, client_address)
        except OSError:
            pass            # stderr on a full disk: this can be the thread that takes all connections


# ------------------------------------------------------------------------------- the sender of a record

def _ip(text):
    try:
        return str(ipaddress.ip_address(text.strip()))
    except (AttributeError, ValueError):
        return None


def _from_proxy(conf, header):
    """The address in the header that conf["client_ip_header"] names, or None."""
    name = conf.get("client_ip_header")
    return _ip((header(name) or "").split(",")[-1]) if name else None


def visitor(conf, header, peer):
    """Who a request counts for at the Door: the address the proxy names (or else the socket's), as the sender of
    08 10.3, one IPv4 address or one IPv6 /48. None, not counted, for loopback with no address from a proxy."""
    named = _from_proxy(conf, header)
    try:
        ip = ipaddress.ip_address(named or peer)
    except ValueError:
        return "unknown"
    if ip.version == 6 and ip.ipv4_mapped:
        ip = ip.ipv4_mapped
    if ip.is_loopback and not named:
        return None
    return str(ipaddress.ip_network((ip, 48), strict=False)) if ip.version == 6 else str(ip)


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
    return _from_proxy(conf, header) or _ip(peer or "") or "unknown"
