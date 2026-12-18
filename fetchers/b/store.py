"""08 §10.3: what an oracle does with the records of wallets: intake with per-sender queues, setting aside,
holding one request and one keep per user ID, deleting, and writing to disk."""
import collections
import errno
import ipaddress
import itertools
import json
import os
import threading
import time


_DIR_SYNC_IGNORE = frozenset(
    getattr(errno, name)
    for name in ("EINVAL", "EBADF", "EPERM", "EACCES", "ENOTSUP", "EOPNOTSUPP", "EISDIR")
    if hasattr(errno, name)
)


def _hex_id(v):
    if isinstance(v, (bytes, bytearray)):
        return v.hex()
    return v if isinstance(v, str) else ""


def _sync_dir(path):
    d = os.path.dirname(path) or "."
    try:
        fd = os.open(d, os.O_RDONLY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
    except OSError as e:
        if e.errno not in _DIR_SYNC_IGNORE:
            raise

from goose3 import records

from . import build, files


def sender_of(text):
    """A sender is one IPv4 address or one IPv6 /48 (08 §10.3 Limits)."""
    try:
        a = ipaddress.ip_address(text.strip())
    except ValueError:
        return text
    if a.version == 6:
        if a.ipv4_mapped is not None:
            return str(a.ipv4_mapped)
        return str(ipaddress.ip_network((a, 48), strict=False))
    return str(a)


class Item:
    __slots__ = ("kind", "raw", "sender", "event", "result")

    def __init__(self, kind, raw, sender):
        self.kind, self.raw, self.sender = kind, raw, sender
        self.event = threading.Event()
        self.result = None


class Store:
    def __init__(self, oracle, path):
        self.o = oracle                       # tip(), newest_users(), tip_state(), params, knobs, lk, log(), passon()
        self.path = path
        self.req = {}                         # user id -> Rec held
        self.keep = {}
        self.aside_req = {}
        self.aside_keep = {}
        self.passed = {}                      # hash -> None (insertion-ordered cap)
        self.vcache = {}                      # record hash -> reason string or None
        self.cv = threading.Condition()
        self.q = {"keep": collections.OrderedDict(), "request": collections.OrderedDict()}
        self.max_tip = 0
        self.max_tip_id = ""
        self.keep_prune_floor = 0
        self.dirty = False
        self.last_save = 0.0
        self._save_lock = threading.Lock()
        self.senders = [collections.defaultdict(set), collections.defaultdict(set)]   # [older, current]
        self.cap = oracle.knobs["per_sender_queue"]
        self.stop = False

    # ------------------------------------------------------------ signatures
    def sigcheck(self, rec):
        """None if A(pk) == addr and the signatures verify, else the reason. Cached by the hash of the bytes."""
        if rec.h in self.vcache:
            return self.vcache[rec.h]
        p = self.o.params
        if rec.kind == "request":
            ok, agr = records.verify_request(p, rec.obj)
            reason = None
            if not ok:
                reason = "A(pk) is not addr or the signature does not verify"
            elif rec.obj.agreed and not agr:
                reason = "the agreement signature does not verify"
        else:
            reason = None if records.verify_keep(p, rec.obj) else "A(pk) is not addr or the signature does not verify"
        if len(self.vcache) > 200000:
            self.vcache.clear()
        self.vcache[rec.h] = reason
        return reason

    def verify(self, rec):
        return self.sigcheck(rec) is None

    # ------------------------------------------------------------ intake queue
    def submit(self, kind, raw, sender, wait=20.0):
        """Hand a record in. The queue of its kind is served in turns over the senders, one record per sender
        per turn, and of one sender the newest first; a sender keeps only a few records waiting."""
        item = Item(kind, raw, sender)
        dropped = None
        with self.cv:
            qs = self.q.get(kind)
            if qs is None:
                return {"result": "refused", "reason": "unknown record type"}
            lst = qs.setdefault(sender, [])
            lst.append(item)
            if not sender.startswith("oracle:") and len(lst) > self.cap:
                dropped = lst.pop(0)
            self.cv.notify()
        if dropped is not None:
            dropped.result = ("refused", "too many records waiting from this sender")
            self.o.log("record", type=dropped.kind, user_id=_uid(dropped.raw), result="refused",
                       reason=dropped.result[1], sender=dropped.sender)
            dropped.event.set()
        if wait and item.event.wait(wait):
            return {"result": item.result[0], "reason": item.result[1]}
        return {"result": "queued", "reason": "waiting in the sender's queue"}

    def _next(self):
        for kind in ("keep", "request"):          # keep records are checked before requests
            qs = self.q[kind]
            if qs:
                sender = next(iter(qs))
                lst = qs.pop(sender)
                item = lst.pop()                   # the newest first
                if lst:
                    qs[sender] = lst                # to the back of the turn
                return item
        return None

    def worker(self):
        while not self.stop:
            with self.cv:
                item = self._next()
                if item is None:
                    self.cv.wait(0.2)
                    continue
            try:
                res = self.process(item.kind, item.raw, item.sender)
            except Exception as e:                    # never die
                res = ("refused", "internal error: %r" % (e,))
            item.result = res
            self.o.log("record", type=item.kind, user_id=_uid(item.raw), result=res[0], reason=res[1],
                       sender=item.sender)
            item.event.set()

    # ------------------------------------------------------------ the checks
    def process(self, kind, raw, sender, recheck=False):
        """08 §10.3, in the written order. Returns (result, reason)."""
        o = self.o
        try:
            rec = build.decode(kind, raw)
        except Exception as e:
            return ("refused", "layout: %s" % (e,))
        o_uid = rec.obj.user_id
        if not recheck and not sender.startswith("oracle:"):
            self.senders[1][sender].add(o_uid)
        with o.lk:
            if self._known(rec):
                return ("known", "already held or set aside")
            tip = o.chain.tip
            F = o.newest_users()
            S = o.chain.tip_state()
        if rec.obj.made > tip + o.knobs["made_ahead"]:
            return ("refused", "made is more than %d blocks above the tip" % o.knobs["made_ahead"])
        if kind == "request":
            if F is None:
                return ("refused", "code not seen yet (no file yet)")
            fu = F.get(rec.obj.user_id)
            if fu is None:
                return ("refused", "code not seen yet (user not in the file)")
            if not files.name_shows(fu[0], rec.obj.addr):
                return ("refused", "code not seen yet (the name does not show it)")
        else:
            U = S.sci.users.get(rec.obj.user_id)
            if U is None or U.addr != rec.obj.addr or U.move_to == bytes(32):
                return ("refused", "no waiting move for this user and address")
        why = self.sigcheck(rec)
        if why:
            return ("refused", why)
        with o.lk:
            tip = o.chain.tip
            if rec.obj.made > tip:
                res = self._aside(rec)
            else:
                res = self._hold(rec)
            if res[0] in ("taken", "set_aside"):
                self._pass_on(rec)
            return res

    def _known(self, rec):
        d = self.req if rec.kind == "request" else self.keep
        a = self.aside_req if rec.kind == "request" else self.aside_keep
        for m in (d, a):
            x = m.get(rec.obj.user_id)
            if x is not None and x.h == rec.h:
                return True
        return False

    def _hold(self, rec):
        d = self.req if rec.kind == "request" else self.keep
        uid = rec.obj.user_id
        x = d.get(uid)
        if x is not None and build.key_of(x) <= build.key_of(rec):
            return ("refused", "a record with a higher made (or better tie-break) is held")
        d[uid] = rec
        self.dirty = True
        return ("taken", "")

    def _aside(self, rec):
        d = self.aside_req if rec.kind == "request" else self.aside_keep
        uid = rec.obj.user_id
        x = d.get(uid)
        if x is not None and build.key_of(x) <= build.key_of(rec):
            return ("refused", "a record set aside has a higher made")
        d[uid] = rec
        self.dirty = True
        return ("set_aside", "made is above the tip; used when the tip reaches it")

    def _pass_on(self, rec):
        if rec.h in self.passed:
            return
        self.passed[rec.h] = None
        if len(self.passed) > 100000:
            self.passed = dict(itertools.islice(self.passed.items(), len(self.passed) - 50000, None))
        self.o.passon(rec)

    def note_tip(self, tip, tip_id=None, prev_at_max=None, reorg_depth=1):
        """Records the high-water chain tip + identity; returns True iff pruning held keeps is safe."""
        tid = _hex_id(tip_id)
        prev = _hex_id(prev_at_max)
        depth = max(1, int(reorg_depth))
        if tip < self.max_tip:
            new_floor = max(self.keep_prune_floor, self.max_tip + depth)
            if new_floor != self.keep_prune_floor:
                self.keep_prune_floor = new_floor
                self.dirty = True
            return False
        if self.max_tip > 0 and self.max_tip_id:
            if tip == self.max_tip and tid and tid != self.max_tip_id:
                self.max_tip_id = tid
                self.keep_prune_floor = max(self.keep_prune_floor, tip + depth)
                self.dirty = True
                return False
            if tip > self.max_tip and prev and prev != self.max_tip_id:
                self.max_tip = tip
                self.max_tip_id = tid
                self.keep_prune_floor = max(self.keep_prune_floor, tip + depth)
                self.dirty = True
                return False
        if tip > self.max_tip or (tip == self.max_tip and tid and not self.max_tip_id):
            self.max_tip = tip
            if tid:
                self.max_tip_id = tid
            self.dirty = True
        return tip >= self.max_tip and tip >= self.keep_prune_floor

    # ------------------------------------------------------------ housekeeping (under the lock)
    def sweep(self, prune_keeps=True):
        """Deletions of 08 §10.3 and the second look at what was set aside."""
        o = self.o
        tip = o.chain.tip
        S = o.chain.tip_state()
        F = o.newest_users()
        life = o.knobs["request_life_blocks"]
        age = o.params.SNAP_AGE_BLOCKS
        for uid, r in list(self.req.items()):
            gone = r.obj.made + life + age < tip
            if not gone and F is not None:
                fu = F.get(uid)
                gone = fu is None or not files.name_shows(fu[0], r.obj.addr)
            if gone:
                del self.req[uid]
                self.dirty = True
        if prune_keeps and tip >= self.max_tip and tip >= self.keep_prune_floor:
            for uid, r in list(self.keep.items()):
                if getattr(r.obj, "made", 0) > tip:
                    continue
                U = S.sci.users.get(uid)
                if U is None or U.addr != r.obj.addr:
                    del self.keep[uid]
                    self.dirty = True
        for d in (self.aside_req, self.aside_keep):
            for uid, r in list(d.items()):
                if r.obj.made <= tip:
                    del d[uid]
                    self.dirty = True
                    with self.cv:
                        self.q[r.kind].setdefault("oracle:aside", []).append(Item(r.kind, r.raw, "oracle:aside"))
                        self.cv.notify()

    def held_set(self):
        """A copy of what is held now (the fixed set of a turn is taken from this)."""
        s = build.RecSet()
        for r in list(self.req.values()) + list(self.keep.values()):
            s.add(r)
        return s

    def counts(self):
        return {"requests": len(self.req), "keeps": len(self.keep)}

    def aside_count(self):
        return len(self.aside_req) + len(self.aside_keep)

    def new_export(self):
        self.senders = [self.senders[1], collections.defaultdict(set)]

    def top_senders(self):
        m = collections.defaultdict(set)
        for b in self.senders:
            for s, u in b.items():
                m[s] |= u
        top = sorted(m.items(), key=lambda kv: (-len(kv[1]), kv[0]))[:5]
        return [[s, len(u)] for s, u in top]

    # ------------------------------------------------------------ disk
    def save(self, force=False):
        if not self.path:
            return
        with self._save_lock:
            with self.o.lk:
                if not self.dirty:
                    return
                if not force and time.time() - self.last_save < 1.0:
                    return
                if len(self.passed) > 100000:
                    self.passed = dict(itertools.islice(self.passed.items(), len(self.passed) - 100000, None))
                obj = {"requests": [r.raw.hex() for r in self.req.values()],
                       "keeps": [r.raw.hex() for r in self.keep.values()],
                       "aside_requests": [r.raw.hex() for r in self.aside_req.values()],
                       "aside_keeps": [r.raw.hex() for r in self.aside_keep.values()],
                       "passed": [h.hex() for h in self.passed],
                       "max_tip": self.max_tip,
                       "max_tip_id": self.max_tip_id,
                       "keep_prune_floor": self.keep_prune_floor}
                self.dirty = False
            tmp = self.path + ".tmp"
            try:
                with open(tmp, "w") as f:
                    json.dump(obj, f)
                    f.flush()
                    os.fsync(f.fileno())
                os.replace(tmp, self.path)
                _sync_dir(self.path)
                with self.o.lk:
                    self.last_save = time.time()
            except Exception:
                with self.o.lk:
                    self.dirty = True
                raise

    def load(self):
        try:
            obj = json.load(open(self.path))
        except Exception:
            return
        if not isinstance(obj, dict):
            return
        mt = obj.get("max_tip", 0)
        if isinstance(mt, int) and not isinstance(mt, bool) and mt > self.max_tip:
            self.max_tip = mt
            mti = obj.get("max_tip_id", "")
            if isinstance(mti, str):
                self.max_tip_id = mti
        kpf = obj.get("keep_prune_floor", 0)
        if isinstance(kpf, int) and not isinstance(kpf, bool) and kpf > self.keep_prune_floor:
            self.keep_prune_floor = kpf
        for key, d, kind in (("requests", self.req, "request"), ("keeps", self.keep, "keep"),
                             ("aside_requests", self.aside_req, "request"),
                             ("aside_keeps", self.aside_keep, "keep")):
            items = obj.get(key, [])
            if not isinstance(items, list):
                continue
            for h in items:
                try:
                    r = build.decode(kind, bytes.fromhex(h))
                    d[r.obj.user_id] = r
                except Exception:
                    pass
        passed = obj.get("passed", [])
        if isinstance(passed, list):
            for h in passed[-100000:]:
                try:
                    self.passed[bytes.fromhex(h)] = None
                except Exception:
                    pass


def _uid(raw):
    try:
        return int.from_bytes(raw[2:6], "little")
    except Exception:
        return None
