"""Fetcher A: holding and taking records (08 section 10.3)."""
import collections
import errno
import ipaddress
import json
import os
import threading

from goose3.state import ZERO32

from . import core as C
from . import recs
from .recs import Rec


def sender_of(text):
    """08 10.3 Limits: a sender is one IPv4 address or one IPv6 /48."""
    try:
        ip = ipaddress.ip_address(text.split("%")[0])
    except ValueError:
        return text
    if ip.version == 6:
        if ip.ipv4_mapped is not None:
            return str(ip.ipv4_mapped)
        return str(ipaddress.ip_network((int(ip) >> 80 << 80, 48)))
    return str(ip)


class Job:
    __slots__ = ("rec", "sender", "done", "result", "reason", "origin")

    def __init__(self, rec, sender):
        self.rec, self.sender = rec, sender
        self.done = threading.Event()
        self.result = self.reason = None
        self.origin = None

    def finish(self, result, reason=""):
        self.result, self.reason = result, reason
        self.done.set()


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


class Store:
    """The held records, the set-aside ones, the queues of intake. `ctx` gives .params, .knobs, .pub()
    (the tip, its state), .newest_file() and .event(...), .pass_on(rec, origin)."""

    def __init__(self, ctx, path=None):
        self.ctx, self.path = ctx, path
        self.lock = threading.RLock()
        self._save_lock = threading.Lock()
        self.req, self.keep = {}, {}
        self.aside_req, self.aside_keep = {}, {}
        self.max_tip = 0
        self.max_tip_id = ""
        self.keep_prune_floor = 0
        self.dirty = False
        self.q = {"keep": collections.OrderedDict(), "request": collections.OrderedDict()}
        self.qcv = threading.Condition(self.lock)
        self.sender_uids = collections.defaultdict(set)
        self._load()

    # ------------------------------------------------------------ disk
    def _load(self):
        if not self.path or not os.path.exists(self.path):
            return
        try:
            d = json.load(open(self.path))
        except Exception:
            return
        if not isinstance(d, dict):
            return
        mt = d.get("max_tip", 0)
        if isinstance(mt, int) and not isinstance(mt, bool) and mt > self.max_tip:
            self.max_tip = mt
            mti = d.get("max_tip_id", "")
            if isinstance(mti, str):
                self.max_tip_id = mti
        kpf = d.get("keep_prune_floor", 0)
        if isinstance(kpf, int) and not isinstance(kpf, bool) and kpf > self.keep_prune_floor:
            self.keep_prune_floor = kpf
        for name, kind, dst in (("requests", "request", self.req), ("keeps", "keep", self.keep),
                                ("aside_requests", "request", self.aside_req),
                                ("aside_keeps", "keep", self.aside_keep)):
            items = d.get(name, [])
            if not isinstance(items, list):
                continue
            for h in items:
                try:
                    r = recs.parse(kind, bytes.fromhex(h))
                except Exception:
                    continue
                if r is not None:
                    dst[r.uid] = r

    def note_tip(self, tip, tip_id=None, prev_at_max=None, reorg_depth=1):
        """Records the high-water chain tip + identity; returns True iff pruning held keeps is safe."""
        tid = _hex_id(tip_id)
        prev = _hex_id(prev_at_max)
        depth = max(1, int(reorg_depth))
        with self.lock:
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

    def save(self):
        if not self.path:
            return
        with self._save_lock:
            with self.lock:
                if not self.dirty:
                    return
                d = {"requests": [r.raw.hex() for r in self.req.values()],
                     "keeps": [r.raw.hex() for r in self.keep.values()],
                     "aside_requests": [r.raw.hex() for r in self.aside_req.values()],
                     "aside_keeps": [r.raw.hex() for r in self.aside_keep.values()],
                     "max_tip": self.max_tip,
                     "max_tip_id": self.max_tip_id,
                     "keep_prune_floor": self.keep_prune_floor}
                self.dirty = False
            tmp = self.path + ".tmp"
            try:
                with open(tmp, "w") as f:
                    json.dump(d, f)
                    f.flush()
                    os.fsync(f.fileno())
                os.replace(tmp, self.path)
                _sync_dir(self.path)
            except Exception:
                with self.lock:
                    self.dirty = True
                raise

    # ------------------------------------------------------------ views
    def counts(self):
        with self.lock:
            return len(self.req), len(self.keep), len(self.aside_req) + len(self.aside_keep)

    def held_records(self):
        with self.lock:
            return list(self.req.values()) + list(self.keep.values())

    def _known(self, rec):
        d = (self.req if rec.kind == "request" else self.keep)
        a = (self.aside_req if rec.kind == "request" else self.aside_keep)
        for m in (d, a):
            x = m.get(rec.uid)
            if x is not None and x.raw == rec.raw:
                return True
        return False

    # ------------------------------------------------------------ the tests
    def cheap(self, rec):
        """10.3, up to the signature check. Returns (ok, reason)."""
        pub = self.ctx.pub()
        o = rec.obj
        if o.made > pub.tip + self.ctx.knobs["made_ahead"]:
            return False, "made is more than %d blocks above the tip" % self.ctx.knobs["made_ahead"]
        if rec.kind == "request":
            f = self.ctx.newest_file()
            if f is None:
                return False, "no file accepted yet"
            u = f.users.get(o.user_id)
            if u is None:
                return False, "user not in the file"
            if not C.shows_code(u[0], o.addr):
                return False, "code not seen yet"
        else:
            U = pub.state.sci.user(o.user_id)
            if U is None or U.addr != o.addr:
                return False, "user does not pay this address"
            if U.move_to == ZERO32:
                return False, "no waiting move"
        return True, ""

    def _place(self, rec, origin):
        """Signature already checked. Hold it or set it aside; returns the result."""
        pub = self.ctx.pub()
        with self.lock:
            if rec.made > pub.tip:
                d = self.aside_req if rec.kind == "request" else self.aside_keep
                res = "set_aside"
            else:
                d = self.req if rec.kind == "request" else self.keep
                res = "taken"
            cur = d.get(rec.uid)
            if cur is None or recs.better(rec, cur):
                d[rec.uid] = rec
                self.dirty = True
        self.ctx.pass_on(rec, origin)
        return res

    # ------------------------------------------------------------ intake
    def submit(self, kind, raw, sender, origin=None, wait=0.0):
        """A record handed in. `sender` is the sender label (an address, or "oracle:j")."""
        rec = recs.parse(kind, raw)
        if rec is None:
            return self._out(kind, 0, sender, "refused", "layout", None)
        if not sender.startswith("oracle:"):
            with self.lock:
                self.sender_uids[sender].add(rec.uid)
        with self.lock:
            if self._known(rec):
                return self._out(kind, rec.uid, sender, "known", "", None)
        ok, why = self.cheap(rec)
        if not ok:
            return self._out(kind, rec.uid, sender, "refused", why, None)
        job = Job(rec, sender)
        with self.lock:
            dq = self.q[kind].setdefault(sender, collections.deque())
            cap = self.ctx.knobs["per_sender_queue"]
            if not sender.startswith("oracle:") and len(dq) >= cap:
                old = dq.popleft()
                old.finish("refused", "queue full for this sender")
                self._ev(old.rec.kind, old.rec.uid, old.sender, "refused", "queue full for this sender")
            dq.append(job)
            job.origin = origin
            self.qcv.notify()
        if wait and job.done.wait(wait):
            return job.result, job.reason
        return "queued", ""

    def _out(self, kind, uid, sender, result, reason, _):
        self._ev(kind, uid, sender, result, reason)
        return result, reason

    def _ev(self, kind, uid, sender, result, reason):
        self.ctx.event("record", type=kind, user_id=uid, result=result, reason=reason, sender=sender)

    def _next(self):
        """Keep records first; each queue in turns over the senders, one record per sender per turn, the
        newest of a sender first."""
        for kind in ("keep", "request"):
            q = self.q[kind]
            if q:
                sender = next(iter(q))
                dq = q[sender]
                job = dq.pop()
                if dq:
                    q.move_to_end(sender)
                else:
                    del q[sender]
                return job
        return None

    def worker(self, stop):
        while not stop.is_set():
            with self.lock:
                job = self._next()
                if job is None:
                    self.qcv.wait(0.2)
                    continue
            self._work(job)

    def _work(self, job):
        rec = job.rec
        try:
            if not recs.sigs_ok(self.ctx.params, rec):
                res, why = "refused", "bad signature"
            else:
                # tests again: the tip or the file may have moved while it waited
                ok, why = self.cheap(rec)
                if not ok:
                    res = "refused"
                else:
                    res, why = self._place(rec, job.origin), ""
        except Exception as e:           # never let a bad record kill the worker
            res, why = "refused", "error %r" % (e,)
        job.finish(res, why)
        self._ev(rec.kind, rec.uid, job.sender, res, why)

    # ------------------------------------------------------------ the tip or the file moved
    def maintain(self, prune_keeps=True):
        """Take set-aside records whose `made` the tip has reached; delete what 10.3 deletes."""
        pub = self.ctx.pub()
        f = self.ctx.newest_file()
        life = self.ctx.knobs["request_life_blocks"] + self.ctx.params.SNAP_AGE_BLOCKS
        again = []
        with self.lock:
            for d in (self.aside_req, self.aside_keep):
                for uid in [u for u, r in d.items() if r.made <= pub.tip]:
                    again.append(d.pop(uid))
                    self.dirty = True
            for uid, r in list(self.req.items()):
                gone = r.made + life < pub.tip
                if f is not None:
                    u = f.users.get(uid)
                    if u is None or not C.shows_code(u[0], r.obj.addr):
                        gone = True
                if gone:
                    del self.req[uid]
                    self.dirty = True
            if prune_keeps and pub.tip >= self.max_tip and pub.tip >= self.keep_prune_floor:
                for uid, r in list(self.keep.items()):
                    if getattr(r, "made", 0) > pub.tip:
                        continue
                    U = pub.state.sci.user(uid)
                    if U is None or U.addr != r.obj.addr:
                        del self.keep[uid]
                        self.dirty = True
        for r in again:
            if recs.sigs_ok(self.ctx.params, r):
                ok, why = self.cheap(r)
                if ok:
                    res = self._place(r, None)
                else:
                    res = "refused"
                self._ev(r.kind, r.uid, "aside", res, why if res == "refused" else "was set aside")

    def reset_senders(self):
        with self.lock:
            top = sorted(((s, len(u)) for s, u in self.sender_uids.items()), key=lambda x: (-x[1], x[0]))[:5]
            self.sender_uids.clear()
        return [[s, n] for s, n in top]
