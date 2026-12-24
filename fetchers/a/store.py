"""Fetcher A: holding and taking records (08 section 10.3)."""
import collections
import ipaddress
import json
import os
import threading

from goose3.state import ZERO32

from .. import wire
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


class Store:
    """The held records, the set-aside ones, the queues of intake. `ctx` gives .params, .knobs, .pub()
    (the tip, its state), .chain.synced, .newest_file() and .event(...), .pass_on(rec, origin)."""

    def __init__(self, ctx, path=None):
        self.ctx, self.path = ctx, path
        self.lock = threading.RLock()
        self.req, self.keep = {}, {}
        self.aside_req, self.aside_keep = {}, {}
        self.highest = 0                 # the highest tip seen, also before a restart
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
        h = d.get("highest")
        self.highest = h if type(h) is int and h >= 0 else 0
        for name, kind, dst in (("requests", "request", self.req), ("keeps", "keep", self.keep),
                                ("aside_requests", "request", self.aside_req),
                                ("aside_keeps", "keep", self.aside_keep)):
            for h in d.get(name, []):
                try:
                    r = recs.parse(kind, bytes.fromhex(h))
                except (TypeError, ValueError):
                    continue                  # a damaged entry costs only itself
                if r is not None and recs.sigs_ok(self.ctx.params, r):
                    dst[r.uid] = r

    def save(self):
        if not self.path:
            return
        with self.lock:
            if not self.dirty:
                return
            self.dirty = False
            d = {"requests": [r.raw.hex() for r in self.req.values()],
                 "keeps": [r.raw.hex() for r in self.keep.values()],
                 "aside_requests": [r.raw.hex() for r in self.aside_req.values()],
                 "aside_keeps": [r.raw.hex() for r in self.aside_keep.values()],
                 "highest": self.highest}
        tmp = self.path + ".tmp"
        try:
            with open(tmp, "w") as f:
                json.dump(d, f)
                f.flush()
                os.fsync(f.fileno())          # on the disk before it replaces the old file
            os.replace(tmp, self.path)
        except Exception:
            self.dirty = True                 # the change is not saved: try again at the next save
            try:
                os.remove(tmp)                # the half-written copy must not keep the disk full
            except OSError:
                pass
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
        x, y = d.get(rec.uid), a.get(rec.uid)
        if x is not None and x.raw == rec.raw:
            return True
        # one that is set aside although its `made` is reached (see maintain) is tested again when it comes again
        return y is not None and y.raw == rec.raw and rec.made > self.ctx.pub().tip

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
            if kind not in ("request", "keep"):
                kind = "unknown"             # the caller's own text stays out of the log
            return self._out(kind, 0, sender, "refused", "layout", None)
        if not sender.startswith("oracle:"):
            with self.lock:
                wire.note_uid(self.sender_uids, sender, rec.uid)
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
    def maintain(self):
        """Take set-aside records whose `made` the tip has reached; delete what 10.3 deletes."""
        pub = self.ctx.pub()
        f = self.ctx.newest_file()
        life = self.ctx.knobs["request_life_blocks"] + self.ctx.params.SNAP_AGE_BLOCKS
        again = []
        with self.lock:
            # a copy that is short for a while (a restart, a reset, a node that syncs again) does not show the
            # user's link yet: no keep goes before the copy has caught up
            caught_up = self.ctx.chain.synced and pub.tip >= self.highest
            if pub.tip > self.highest:
                self.highest = pub.tip
                self.dirty = True
            # what would be refused only because the copy is short, or because there is no file yet, stays aside
            for uid, r in list(self.aside_req.items()):
                if r.made <= pub.tip and (f is not None or r.made + life < pub.tip):
                    again.append(self.aside_req.pop(uid))
                    self.dirty = True
            for uid, r in list(self.aside_keep.items()):
                if r.made <= pub.tip and (caught_up or self.cheap(r)[0]):
                    again.append(self.aside_keep.pop(uid))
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
            for uid, r in list(self.keep.items()):
                U = pub.state.sci.user(uid)
                if caught_up and r.made <= pub.tip and (U is None or U.addr != r.obj.addr):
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
