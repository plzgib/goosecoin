"""The goose pool (07 §6, INTERFACE §4; brief PH, PW, PS, PP, PD). No sockets, no threads, no
clock of its own.

    Pool(params, core, operator_addr, data_dir, name, limits=None)
    hello(addr, pk, expiry, sig, peer, now)   -> {"ok": True, session, extranonce, until} | {"ok": False, error, detail}
    work(session, now)                        -> {"ok": True, job, header, target, share_target, height} | error
    share(session, job, nonce, now)           -> {"ok": True, block} | error
    tick(now)                                 -> [events]       status(now) -> dict       close()

Used by one thread at a time; the time enters as `now`; no call raises for anything a miner can
send (a bug of the
pool itself is caught at the border of the call, logged, and answered `busy`). The words of
`error` are those of
INTERFACE §7. Bytes are bytes here: the network part turns them into hex."""
import hashlib
import logging
import os
import secrets
import struct
from array import array
from bisect import bisect_left
from collections import deque
from dataclasses import dataclass, replace

from goose3 import crypto
from goose3.errors import NodeFault
from goose3.hashing import address_of
from goose3.params import is_reserved
from goose3.pow import work_of_target

from . import rx
from .corereads import knows
from .poolstore import PoolStore

log = logging.getLogger("goosenode.mine")

U64 = (1 << 64) - 1


@dataclass(frozen=True)
class PoolLimits:
    # PH-2: sign-ins
    SIGNINS_PER_MINUTE: int = 2           # for one peer address
    SESSIONS_PER_ADDR: int = 4            # live; the oldest ends
    SESSIONS_MAX: int = 20_000            # in all; a new one is refused (`busy`)
    SESSIONS_PER_PEER: int = 32           # one peer address holds at most this many (`busy`)
    ADDR_SILENT: int = 90                 # a fifth session of an address ends one silent (no work asked) this long
    PEERS_MAX: int = 65_536               # peer addresses whose sign-in times are kept
    SIGNIN_AHEAD: int = 24 * 3600         # PH-1
    SESSION_IDLE: int = 3600              # a session with no accepted share for this long ends (asking for work does not count)
    # PW: work
    TEMPLATE_SECONDS: int = 15            # PW-1; half a block time (30-second blocks, 2026-12-02)
    TEMPLATES_KEPT: int = 3               # PW-2
    SHARES_PER_BLOCK: int = 64            # PW-3
    # PS: shares
    NONCES_PER_JOB: int = 4096            # PS-1
    HASHES_PER_SECOND: int = 10           # PS-2, for one session
    BAD_SHARES: int = 20                  # PS-2: this many bad shares ...
    BAD_SECONDS: int = 600                # ... within this long end the session and bar the address this long
    BANS_MAX: int = 100_000
    CHECK_VMS: int = 2                    # PS-4
    FAULT_FILES: int = 8                  # blocks the core refused that are kept on disk
    # PP: the split
    WINDOW: int = 512                     # PP-1
    EVENTS_MAX: int = 1000
    RATE_SECONDS: int = 600               # the span of the hashrate in `status`

    def with_(self, **kw):
        return replace(self, **kw)


def signin_context(params):
    """01 §4, INTERFACE §4: ASCII(NET_ID) || ASCII("/pool"), not one of the six contexts of the
    rules."""
    return params.NET_ID.encode("ascii") + b"/pool"


def signin_message(params, name, expiry):
    """INTERFACE §4: CHAIN_ID || ASCII("pool-signin") || u16(len) || ASCII(pool name) ||
    u64(expiry)."""
    n = name.encode("ascii")
    return params.CHAIN_ID + b"pool-signin" + struct.pack("<H", len(n)) + n + struct.pack("<Q", expiry)


def _err(word, detail=""):
    return {"ok": False, "error": word, "detail": detail}


def _bytes(x, n):
    return isinstance(x, (bytes, bytearray)) and len(x) == n


def _int(x):
    return isinstance(x, int) and not isinstance(x, bool)


class _Session:
    __slots__ = ("id", "addr", "xn", "peer", "created", "until", "last", "last_ok", "digest", "bad", "jobs", "rate_sec",
                 "rate_n", "shares", "alive")

    def __init__(self, sid, addr, xn, peer, now, until, digest):
        self.id, self.addr, self.xn, self.peer = sid, addr, xn, peer
        self.created = self.last = self.last_ok = now     # last: work asked for; last_ok: share accepted
        self.until, self.digest = until, digest
        self.bad = deque()               # times of bad shares, at most BAD_SHARES
        self.jobs = {}                   # template id -> sorted array of the nonces handed in (PS-1)
        self.rate_sec, self.rate_n = -1, 0
        self.shares = 0
        self.alive = True


class _Template:
    __slots__ = ("tid", "tip_id", "height", "base", "body", "target", "share", "built", "split")

    def __init__(self, tid, tip_id, height, base, body, target, share, built, split):
        self.tid, self.tip_id, self.height, self.base, self.body = tid, tip_id, height, base, body
        self.target, self.share, self.built, self.split = target, share, built, split


class Pool:
    def __init__(self, params, core, operator_addr, data_dir, name, limits=None, rng=None, first_extranonce=None,
                 checker=None, ready=None):
        """`rng`: a `random.Random`-like object for session names (tests); `first_extranonce`:
        the first extranonce
        to give (tests and scenarios); the default is a random start. `checker`: tests give their
        own hash checker."""
        if not _bytes(operator_addr, 32) or is_reserved(bytes(operator_addr)):
            raise ValueError("the operator's address must be a plain address")
        if not isinstance(name, str) or not name or len(name) > 128 or not name.isascii():
            raise ValueError("the pool name is ASCII text")
        if name != name.lower() or any(c in name for c in "/\\:?#@") or any(c.isspace() for c in name):
            raise ValueError("the pool name is lowercase, with no scheme, port, path or blank (INTERFACE §4)")
        self.params, self.core, self.operator = params, core, bytes(operator_addr)
        self._ready = ready or core.ready                          # P-3: the network part passes its own
        self.name = name
        self.L = limits or PoolLimits()
        self.debug = False                      # tests: let a bug raise instead of being caught at the border
        self._rng = rng
        self._ctx = signin_context(params)
        self.checker = checker or rx.Checker(params, self.L.CHECK_VMS)
        self.store = PoolStore(data_dir, params.CHAIN_ID, self.L.WINDOW)
        self.data_dir = data_dir
        rows, self.blocks_found = self.store.load()
        self._win = deque(rows, maxlen=self.L.WINDOW)             # (seq, addr), oldest first
        self._sessions = {}                                       # id -> _Session
        self._by_addr = {}                                        # addr -> [session], oldest first
        self._cache = {}                                          # (peer, digest of a sign-in) -> session
        self._by_peer = {}                                        # peer -> number of live sessions
        self._peers = {}                                          # peer -> deque of sign-in times
        self._bans = {}                                           # peer -> time until which it may not sign in
        self._tpls = []                                           # the templates of the current tip, oldest first
        self._tid = 0
        self._xn = (secrets.randbits(64) if first_extranonce is None else first_extranonce) & U64
        self._events = []
        self._block_id = None
        self._rate = deque(maxlen=20_000)                         # (time, work) of accepted shares
        self._last_prune = 0
        self.faults = 0                                           # blocks that the core refused (PS-3)
        self.template_faults = 0
        self.hashes = 0

    # ------------------------------------------------------------------ the border of every call
    def _guard(self, fn, *args):
        try:
            return fn(*args)
        except NodeFault:
            raise
        except Exception as e:                  # noqa: BLE001
            if self.debug:
                raise
            log.exception("a bug of the pool, caught at the border of a call")
            return _err("busy", f"{type(e).__name__}")

    def hello(self, addr, pk, expiry, sig, peer, now):
        return self._guard(self._hello, addr, pk, expiry, sig, peer, now)

    def work(self, session, now):
        return self._guard(self._work, session, now)

    def share(self, session, job, nonce, now):
        return self._guard(self._share, session, job, nonce, now)

    def tick(self, now):
        return self._guard(self._tick, now)

    def status(self, now):
        return self._guard(self._status, now)

    # ------------------------------------------------------------------ small things
    def _event(self, kind, **data):
        if len(self._events) < self.L.EVENTS_MAX:
            self._events.append({"kind": kind, **data})

    def _name_bits(self):
        if self._rng is not None:
            return self._rng.getrandbits(128)
        return secrets.randbits(128)

    def _end(self, s, why, now):
        if not s.alive:
            return
        s.alive = False
        self._sessions.pop(s.id, None)
        row = self._by_addr.get(s.addr)
        if row is not None:
            if s in row:
                row.remove(s)
            if not row:
                del self._by_addr[s.addr]
        if self._cache.get(s.digest) is s:
            del self._cache[s.digest]
        n = self._by_peer.get(s.peer, 1) - 1
        if n > 0:
            self._by_peer[s.peer] = n
        else:
            self._by_peer.pop(s.peer, None)
        s.jobs.clear()
        self._event("session_end", session=s.id, addr=s.addr, why=why, time=now)

    def _live(self, session, now):
        if not isinstance(session, str) or len(session) > 64:
            return None
        s = self._sessions.get(session)
        if s is None:
            return None
        if now >= s.until or now - s.last_ok >= self.L.SESSION_IDLE:
            self._end(s, "expired", now)
            return None
        return s

    # ------------------------------------------------------------------ sign-in (PH)
    def _hello(self, addr, pk, expiry, sig, peer, now):
        L = self.L
        # one bounded parse: types and lengths only (PD-1)
        if not (_bytes(addr, 32) and _bytes(pk, crypto.PK_BYTES) and _bytes(sig, crypto.SIG_BYTES) and _int(expiry)
                and 0 <= expiry <= U64):
            return _err("bad_request", "the sign-in is not in the form of INTERFACE §4")
        addr, pk, sig = bytes(addr), bytes(pk), bytes(sig)
        if is_reserved(addr):                                      # PH-1
            return _err("not_allowed", "this address cannot be paid")
        if expiry <= now:
            return _err("bad_request", "the sign-in has run out")
        if expiry > now + L.SIGNIN_AHEAD:
            return _err("bad_request", "the sign-in is valid for more than 24 hours")
        try:
            hash(peer)
        except TypeError:
            return _err("bad_request", "no peer address")
        if self._bans.get(peer, 0) > now:                          # P-1: a peer is barred, never an address
            return _err("not_allowed", "this peer address is barred for a while")
        if address_of(pk) != addr:                                 # PH-1: A(pk) == addr
            return _err("not_allowed", "the key is not the key of this address")
        key = (peer, hashlib.sha3_256(addr + struct.pack("<Q", expiry) + sig).digest())
        s = self._cache.get(key)
        if s is not None and s.alive and now < s.until:            # PH-3: only to the peer that opened it
            return self._signed(s)
        row = self._by_addr.get(addr, [])
        evict = None
        if len(row) >= L.SESSIONS_PER_ADDR:                        # P-1: only one silent for 90 s may be ended
            oldest = min(row, key=lambda x: x.last)
            if now - oldest.last < L.ADDR_SILENT:
                return _err("busy", "this address holds all the sessions it may")
            evict = oldest
        elif len(self._sessions) >= L.SESSIONS_MAX:                # PH-2, before the check
            return _err("busy", "the pool has all the sessions it can hold")
        if evict is None and self._by_peer.get(peer, 0) >= L.SESSIONS_PER_PEER:     # P-2
            return _err("busy", "this peer address holds all the sessions it may")
        if not self._peer_budget(peer, now):                       # PH-2: at most 2 a minute for one peer address
            return _err("too_many", "too many sign-ins from this address")
        if not crypto.verify(pk, signin_message(self.params, self.name, expiry), self._ctx, sig):    # PH-1
            return _err("not_allowed", "the signature is not valid for this pool")
        if evict is not None:
            self._end(evict, "replaced", now)
        self._xn = (self._xn + 1) & U64                            # PH-4: a counter, so never twice
        sid = "%032x" % self._name_bits()
        s = _Session(sid, addr, self._xn, peer, now, expiry, key)
        self._sessions[sid] = s
        self._by_addr.setdefault(addr, []).append(s)
        self._by_peer[peer] = self._by_peer.get(peer, 0) + 1
        self._cache[key] = s
        return self._signed(s)

    @staticmethod
    def _signed(s):
        return {"ok": True, "session": s.id, "extranonce": s.xn, "until": s.until}

    def _peer_budget(self, peer, now):
        """PH-2: the times of the last SIGNINS_PER_MINUTE sign-ins of a peer address are all that
        is kept (a tuple)."""
        L = self.L
        try:
            q = self._peers.get(peer, ())
        except TypeError:
            return False                                           # an unhashable peer: refused
        q = tuple(t for t in q if t > now - 60)
        if len(q) >= L.SIGNINS_PER_MINUTE:
            return False
        if not q and peer not in self._peers and len(self._peers) >= L.PEERS_MAX:
            self._prune_peers(now)
            if len(self._peers) >= L.PEERS_MAX:
                return False
        self._peers[peer] = q + (now,)
        return True

    def _prune_peers(self, now):
        for p in [p for p, q in self._peers.items() if not q or q[-1] <= now - 60]:
            del self._peers[p]

    # ------------------------------------------------------------------ templates (PW-1, PW-2)
    def _split(self, state):
        """PP-1 to PP-4: the members of the next block from the window."""
        p = self.params
        counts, first = {}, {}
        for seq, a in self._win:
            counts[a] = counts.get(a, 0) + 1
            first.setdefault(a, seq)
        core = getattr(self, "core", None)
        isk = (lambda a: knows(core, a)) if core is not None and state is core.tip.state else (lambda a: a in state.accounts)
        known = [a for a in counts if isk(a)]
        new = sorted((a for a in counts if not isk(a)), key=lambda a: first[a])
        chosen = known + new[:p.MAX_NEW_MEMBERS]                   # PP-2: the oldest newcomers go in, the rest wait
        if len(chosen) > p.MAX_SPLIT:                              # PP-3
            chosen.sort(key=lambda a: (-counts[a], first[a]))
            del chosen[p.MAX_SPLIT:]
        return sorted((a, max(1, min(counts[a], p.MAX_WEIGHT))) for a in chosen)

    def _refresh(self, now):
        """The one template for all sessions: new when the tip changed and at most every
        TEMPLATE_SECONDS."""
        core, L = self.core, self.L
        tip = core.tip
        if self._tpls and self._tpls[-1].tip_id != tip.id:
            self._tpls = []
        if not self._ready(now):                                   # PW-4: nothing new while the node is not in step
            return
        if core.not_yet(now):                                      # 07 §3: no new work before the clock reaches the tip's time
            return
        if self._tpls and now - self._tpls[-1].built < L.TEMPLATE_SECONDS and now >= self._tpls[-1].built:
            return
        split = self._split(tip.state)
        t = core.template(self.operator, split, now)
        if t.code is not None and split:
            log.error("the core refused the split (%s): the block pays the operator alone", t.code)
            self.template_faults += 1
            split = []
            t = core.template(self.operator, split, now)
        if t.code is not None:
            log.error("no template: %s", t.code)
            self.template_faults += 1
            return
        self._tid += 1
        hdr = t[0]
        tpl = _Template(self._tid, tip.id, tip.height + 1, hdr, t[1], int.from_bytes(hdr[50:82], "big"),
                        min(self.params.POW_LIMIT, int.from_bytes(hdr[50:82], "big") * L.SHARES_PER_BLOCK),   # PW-3
                        now, split)
        self._tpls.append(tpl)
        del self._tpls[:-L.TEMPLATES_KEPT]

    @staticmethod
    def _header(tpl, xn, nonce):
        return tpl.base[:178] + struct.pack("<QQ", xn, nonce)

    # ------------------------------------------------------------------ work (PW)
    def _work(self, session, now):
        s = self._live(session, now)
        if s is None:
            return _err("no_session", "sign in again")
        s.last = now
        self._refresh(now)
        if self._ready(now) and self.core.not_yet(now):        # 07 §3: plain "not yet", the same word (a member retries on it)
            return _err("not_ready", "not yet: the clock has not reached the time of the last block")
        if not self._ready(now) or not self._tpls:             # PW-4
            return _err("not_ready", "the node is not in step with the chain")
        t = self._tpls[-1]
        return {"ok": True, "job": "%x.%s" % (t.tid, s.id), "header": self._header(t, s.xn, 0),
                "target": t.target.to_bytes(32, "big"), "share_target": t.share.to_bytes(32, "big"),
                "height": t.height}

    # ------------------------------------------------------------------ shares (PS)
    def _share(self, session, job, nonce, now):
        L = self.L
        s = self._live(session, now)                               # PS-1, first: the session lives
        if s is None:
            return _err("no_session", "sign in again")
        if not _int(nonce) or not 0 <= nonce <= U64:
            return _err("bad_request", "a nonce is a number below 2^64")
        self._refresh(now)
        tpl = self._job(s, job)                                    # the job is known and current
        if tpl is None:
            return _err("old_job", "ask for work again")
        seen = s.jobs.get(tpl.tid)
        if seen is None:
            live = {t.tid for t in self._tpls}                     # nonce sets for the valid templates only
            for k in [k for k in s.jobs if k not in live]:
                del s.jobs[k]
            seen = s.jobs[tpl.tid] = array("Q")
        i = bisect_left(seen, nonce)
        if i < len(seen) and seen[i] == nonce or len(seen) >= L.NONCES_PER_JOB:        # this nonce was handed in
            return _err("duplicate", "this nonce was handed in already")
        sec = int(now)                                             # PS-2: at most 10 hashes a second for a session
        if s.rate_sec != sec:
            s.rate_sec, s.rate_n = sec, 0
        if s.rate_n >= L.HASHES_PER_SECOND:
            return _err("too_many", "too many shares a second")
        s.rate_n += 1
        seen.insert(i, nonce)
        hdr = self._header(tpl, s.xn, nonce)
        h = self.checker.hash(hdr, tpl.height)                     # PS-1, last: the one proof-of-work hash
        self.hashes += 1
        v = int.from_bytes(h, "big")
        if v > tpl.share:                                          # PS-2: a bad share
            s.bad.append(now)
            while s.bad and s.bad[0] <= now - L.BAD_SECONDS:
                s.bad.popleft()
            if len(s.bad) >= L.BAD_SHARES:
                if len(self._bans) >= L.BANS_MAX:
                    self._bans.pop(next(iter(self._bans)))
                self._bans[s.peer] = now + L.BAD_SECONDS      # P-1: the peer that opened it, not the address
                self._end(s, "bad_shares", now)
            return _err("low_share", "the hash does not meet the share target")
        taken = False
        if v <= tpl.target and self._ready(now):                   # PS-3, P-3: no block while not ready
            taken = self._offer(s, tpl, hdr, now)
        seq = self.store.add_share(s.addr, now, taken)             # PP-5: share and block count in one commit
        self._win.append((seq, s.addr))                            # in the window before the next template
        if taken:
            self.blocks_found += 1
            self._event("block", height=tpl.height, id=self._block_id, addr=s.addr, time=now)
            self._refresh(now)
        s.shares += 1
        s.last_ok = now
        self._rate.append((now, work_of_target(tpl.share)))
        return {"ok": True, "block": taken}

    def _job(self, s, job):
        """A job id names (template, session); only the last TEMPLATES_KEPT templates of the tip
        are current."""
        if not isinstance(job, str) or len(job) > 80 or "." not in job:
            return None
        a, _, b = job.partition(".")
        if b != s.id:
            return None
        try:
            tid = int(a, 16)
        except ValueError:
            return None
        for t in self._tpls:
            if t.tid == tid and t.tip_id == self.core.tip.id:
                return t
        return None

    def _offer(self, s, tpl, hdr, now):
        """The block goes to the core; True only when the core took it."""
        core = self.core
        blk = hdr + tpl.body
        res = core.offer_block(None, blk, now)
        if res.status in ("accepted", "known"):
            self._block_id = res.id
            return True
        self.faults += 1                                           # a fault of the pool, not of the miner
        log.error("the core refused a block of the pool: %s %s, height %d, header %s", res.status, res.code,
                  tpl.height, hdr.hex())
        self._keep_fault(blk)
        self._event("block_fault", height=tpl.height, status=res.status, code=res.code, addr=s.addr, time=now)
        return False

    def _keep_fault(self, blk):
        try:
            d = os.path.join(self.data_dir, "faults")
            os.makedirs(d, exist_ok=True)
            names = sorted(os.listdir(d))
            for n in names[:-(self.L.FAULT_FILES - 1)] if self.L.FAULT_FILES > 1 else names:
                os.remove(os.path.join(d, n))
            with open(os.path.join(d, "%06d.block" % self.faults), "wb") as f:
                f.write(blk)
        except OSError:
            log.exception("a refused block could not be kept")

    # ------------------------------------------------------------------ tick and status
    def _tick(self, now):
        L = self.L
        for s in [s for s in self._sessions.values() if now >= s.until or now - s.last_ok >= L.SESSION_IDLE]:
            self._end(s, "expired", now)
        if now - self._last_prune >= 10 or now < self._last_prune:
            self._last_prune = now
            self._prune_peers(now)
            for a in [a for a, t in self._bans.items() if t <= now]:
                del self._bans[a]
        self._refresh(now)
        ev, self._events = self._events, []
        return ev

    def _status(self, now):
        L = self.L
        while self._rate and self._rate[0][0] <= now - L.RATE_SECONDS:
            self._rate.popleft()
        rate = 0.0
        if len(self._rate) >= 2:
            span = max(1, now - self._rate[0][0])
            rate = sum(w for _, w in self._rate) / span
        counts = {}
        for _, a in self._win:
            counts[a] = counts.get(a, 0) + 1
        return {"members": len(counts), "shares": len(self._win), "hashrate": rate,
                "blocks_found": self.blocks_found, "sessions": len(self._sessions), "faults": self.faults,
                "window": sorted(counts.items())}

    def close(self):
        self.store.close()
        if hasattr(self.checker, "close"):
            self.checker.close()
