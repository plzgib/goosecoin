"""A small asyncio HTTP client and server (standard library only)."""
import asyncio
import json
import ssl
from urllib.parse import urlsplit

from .. import wire

MAX_CONNECTIONS = 256


async def _read_all(r, limit, timeout):
    """Everything until the peer closes, refusing more than limit bytes."""
    buf = bytearray()
    loop = asyncio.get_event_loop()
    end = loop.time() + timeout
    while True:
        left = end - loop.time()
        if left <= 0:
            raise asyncio.TimeoutError()
        chunk = await asyncio.wait_for(r.read(65536), left)
        if not chunk:
            return bytes(buf)
        buf += chunk
        if len(buf) > limit:
            raise wire.TooLarge("answer over %d bytes" % limit)


async def http(method, url, body=None, headers=None, timeout=10.0, limit=wire.MAX_ORACLE_BODY):
    """Returns (status, headers (lowercase keys), body bytes). One request on one connection; an answer
    of more than limit bytes (plus 64 kB of headers) raises."""
    u = urlsplit(url)
    if u.scheme not in ("http", "https"):
        raise ValueError("only http and https URLs are used: " + url)
    path = u.path or "/"
    if u.query:
        path += "?" + u.query
    # https means TLS, with the system's certificate check and the host name checked; port 443
    tls = ssl.create_default_context() if u.scheme == "https" else None
    port = u.port or (443 if tls else 80)
    r, w = await asyncio.wait_for(
        asyncio.open_connection(u.hostname, port, ssl=tls, server_hostname=u.hostname if tls else None), timeout)
    try:
        h = {"Host": u.netloc, "Connection": "close", "User-Agent": "goose-fetcher"}
        h.update(headers or {})
        if body is not None:
            h["Content-Length"] = str(len(body))
            h.setdefault("Content-Type", "application/json")
        w.write((method + " " + path + " HTTP/1.1\r\n" + "".join("%s: %s\r\n" % kv for kv in h.items())
                 + "\r\n").encode() + (body or b""))
        await asyncio.wait_for(w.drain(), timeout)
        raw = await _read_all(r, limit + 65536, timeout)
    except BaseException:
        w.transport.abort()          # close() alone keeps the socket until the peer has read the whole message
        raise
    finally:
        w.close()
    if not raw:
        raise ConnectionResetError("closed without an answer")
    head, _, rest = raw.partition(b"\r\n\r\n")
    lines = head.decode("latin-1").split("\r\n")
    status = int(lines[0].split()[1])
    hd = {}
    for ln in lines[1:]:
        k, _, v = ln.partition(":")
        hd[k.strip().lower()] = v.strip()
    if hd.get("transfer-encoding", "").lower() == "chunked":
        out, pos = bytearray(), 0
        while True:
            e = rest.index(b"\r\n", pos)
            n = int(rest[pos:e].split(b";")[0], 16)
            if n < 0:                        # a negative size would send pos back and loop for ever
                raise IOError("negative chunk size")
            if n == 0:
                break
            out += rest[e + 2:e + 2 + n]
            pos = e + 2 + n + 2
        rest = bytes(out)
    return status, hd, rest


async def get_json(url, timeout=10.0):
    st, hd, body = await http("GET", url, timeout=timeout, limit=wire.MAX_NODE_ANSWER)
    if st != 200:
        raise IOError("%s answered %d" % (url, st))
    return json.loads(body)


class Server:
    """handler(method, path, query dict, headers dict, body bytes, peer ip) -> (status, obj). door (wire.Door), if
    given, shares out the places of the requests once a head is read: one without a place is answered 503. Only
    a request that names one of peers() in X-Goose-From may have a large body."""

    def __init__(self, handler, door=None, peers=tuple):
        self.handler, self.door, self.peers = handler, door, peers
        self.open = 0

    async def start(self, host, port):
        self.srv = await asyncio.start_server(self._conn, host, port)

    async def _conn(self, r, w):
        if self.open >= MAX_CONNECTIONS:
            w.close()
            return
        self.open += 1
        try:
            await self._serve(r, w)
        finally:
            self.open -= 1

    async def _serve(self, r, w):
        place = None
        try:
            head = await asyncio.wait_for(r.readuntil(b"\r\n\r\n"), 15)
            lines = head.decode("latin-1").split("\r\n")
            method, target, _ = lines[0].split(" ", 2)
            hd = {}
            for ln in lines[1:]:
                k, _, v = ln.partition(":")
                if k:
                    hd[k.strip().lower()] = v.strip()
            path, _, q = target.partition("?")
            peer = (w.get_extra_info("peername") or ("?",))[0]
            if self.door is not None:
                place = self.door.enter(path, lambda name: hd.get(name.lower()), peer)
                if place is None:
                    return await self._answer(w, 503, wire.BUSY)
            n = wire.content_length(hd.get("content-length"),
                                    wire.body_limit(path, hd.get("x-goose-from"), self.peers()))
            if place is not None and not self.door.large(place, n):
                return await self._answer(w, 503, wire.BUSY)
            body = await asyncio.wait_for(r.readexactly(n), 15) if n else b""
            query = dict(p.split("=", 1) for p in q.split("&") if "=" in p)
            try:
                status, obj = await self.handler(method, path, query, hd, body, peer)
            except Exception as e:  # report, do not die
                import traceback
                traceback.print_exc()
                status, obj = 500, {"error": repr(e)}
            await self._answer(w, status, obj)
        except Exception:
            pass
        finally:
            if place is not None:
                self.door.leave(place)
            try:
                w.close()
            except Exception:
                pass

    async def _answer(self, w, status, obj):
        data = json.dumps(obj).encode()
        w.write(("HTTP/1.1 %d X\r\nContent-Type: application/json\r\nContent-Length: %d\r\n"
                 "Connection: close\r\n\r\n" % (status, len(data))).encode() + data)
        await asyncio.wait_for(w.drain(), 15)
