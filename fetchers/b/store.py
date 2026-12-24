"""08 §10.3: what an oracle does with the records of wallets: intake with per-sender queues, setting aside,
holding one request and one keep per user ID, deleting, and writing to disk."""
import collections
import ipaddress
import json
import os
import threading
import time

from goose3 import records

from .. import wire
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
        self.highest = 0                      # the highest tip seen, also before a restart
        self.passed = set()                   # hashes passed on
        self.vcache = {}                      # record hash -> reason string or None
        self.cv = threading.Condition()
        self.q = {"keep": collections.OrderedDict(), "request": collections.OrderedDict()}
        self.dirty = False
        self.last_save = float("-inf")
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
            qs = self.q.get(kind) if isinstance(kind, str) else None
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
            wire.note_uid(self.senders[1], sender, o_uid)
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
        x, y = d.get(rec.obj.user_id), a.get(rec.obj.user_id)
        if x is not None and x.h == rec.h:
            return True
        # one that is set aside although its `made` is reached (see sweep) is tested again when it comes again
        return y is not None and y.h == rec.h and rec.obj.made > self.o.chain.tip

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
        self.passed.add(rec.h)
        if len(self.passed) > 100000:
            self.passed = set(list(self.passed)[50000:])
        self.o.passon(rec)

    # ------------------------------------------------------------ housekeeping (under the lock)
    def sweep(self):
        """Deletions of 08 §10.3 and the second look at what was set aside."""
        o = self.o
        tip = o.chain.tip
        S = o.chain.tip_state()
        F = o.newest_users()
        life = o.knobs["request_life_blocks"]
        age = o.params.SNAP_AGE_BLOCKS
        # a copy that is short for a while (a restart, a reset, a node that syncs again) does not show the user's
        # link yet: no keep goes before the copy has caught up
        caught_up = o.chain.synced and tip >= self.highest
        if tip > self.highest:
            self.highest = tip
            self.dirty = True
        for uid, r in list(self.req.items()):
            gone = r.obj.made + life + age < tip
            if not gone and F is not None:
                fu = F.get(uid)
                gone = fu is None or not files.name_shows(fu[0], r.obj.addr)
            if gone:
                del self.req[uid]
                self.dirty = True
        for uid, r in list(self.keep.items()):
            U = S.sci.users.get(uid)
            if caught_up and r.obj.made <= tip and (U is None or U.addr != r.obj.addr):
                del self.keep[uid]
                self.dirty = True
        # what would be refused only because the copy is short, or because there is no file yet, stays aside
        for d in (self.aside_req, self.aside_keep):
            for uid, r in list(d.items()):
                if r.kind == "request":
                    ready = F is not None or r.obj.made + life + age < tip
                else:
                    U = S.sci.users.get(uid)
                    ready = caught_up or (U is not None and U.addr == r.obj.addr and U.move_to != bytes(32))
                if r.obj.made <= tip and ready:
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
        if not self.dirty:
            return
        if not force and time.monotonic() - self.last_save < 1.0:
            return
        with self.o.lk:
            obj = {"requests": [r.raw.hex() for r in self.req.values()],
                   "keeps": [r.raw.hex() for r in self.keep.values()],
                   "aside_requests": [r.raw.hex() for r in self.aside_req.values()],
                   "aside_keeps": [r.raw.hex() for r in self.aside_keep.values()],
                   "passed": [h.hex() for h in self.passed],
                   "highest": self.highest}
            self.dirty = False
        self.last_save = time.monotonic()          # a failed save is tried again after a second, not at once
        tmp = self.path + ".tmp"
        try:
            with open(tmp, "w") as f:
                json.dump(obj, f)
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

    def load(self):
        try:
            obj = json.load(open(self.path))
        except Exception:
            return
        h = obj.get("highest")
        self.highest = h if type(h) is int and h >= 0 else 0
        for key, d, kind in (("requests", self.req, "request"), ("keeps", self.keep, "keep"),
                             ("aside_requests", self.aside_req, "request"),
                             ("aside_keeps", self.aside_keep, "keep")):
            for h in obj.get(key, []):
                try:
                    r = build.decode(kind, bytes.fromhex(h))
                    if self.verify(r):
                        d[r.obj.user_id] = r
                except Exception:
                    pass
        for h in obj.get("passed", []):
            try:
                self.passed.add(bytes.fromhex(h))
            except (TypeError, ValueError):
                pass


def _uid(raw):
    try:
        return int.from_bytes(raw[2:6], "little")
    except Exception:
        return None
