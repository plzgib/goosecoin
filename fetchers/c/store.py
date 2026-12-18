"""08 section 10.3: taking records from wallets and oracles, per-sender queues, setting aside, holding one
request and one keep record per user ID, deleting, and the disk."""
import asyncio
import collections
import errno
import ipaddress
import itertools
import json
import os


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

from goose3.errors import CodecError
from goose3.state import ZERO32

from .recs import better, get_rec
from .xmlread import shows_code


def sender_key(text):
    """One IPv4 address or one IPv6 /48 (08 section 10.3, Limits)."""
    try:
        ip = ipaddress.ip_address(text.strip("[]"))
    except ValueError:
        return text
    if ip.version == 6:
        if ip.ipv4_mapped is not None:
            return str(ip.ipv4_mapped)
        net = ipaddress.ip_network((int(ip) >> 80 << 80, 48))
        return "v6/" + str(net)
    return str(ip)


class Store:
    def __init__(self, fx):
        self.fx = fx
        self.held = {"request": {}, "keep": {}}      # user ID -> Rec
        self.aside = {"request": {}, "keep": {}}
        self.passed = {}                             # hash -> None (insertion-ordered FIFO cap)
        self.queues = {"keep": {}, "request": {}}    # sender -> deque of (Rec, future)
        self.rr = {"keep": collections.deque(), "request": collections.deque()}
        self.wake = asyncio.Event()
        self.sender_uids = collections.defaultdict(set)   # for the abuse report
        self.max_tip = 0
        self.max_tip_id = ""
        self.keep_prune_floor = 0
        self.dirty = False
        self.path = os.path.join(fx.conf["data_dir"], "records.json")

    # ------------------------------------------------------------ counts, copies
    def counts(self):
        return {"requests": len(self.held["request"]), "keeps": len(self.held["keep"])}

    def aside_count(self):
        return len(self.aside["request"]) + len(self.aside["keep"])

    def all_held(self):
        return list(self.held["request"].values()) + list(self.held["keep"].values())

    def is_held(self, rec):
        return self.held[rec.type].get(rec.uid) is rec or (
            self.held[rec.type].get(rec.uid) is not None and self.held[rec.type][rec.uid].h == rec.h)

    # ------------------------------------------------------------ the checks of 10.3
    def cheap(self, rec):
        """The checks before any signature check, in the order of 10.3. Returns None if they pass, else a reason."""
        fx = self.fx
        tip = fx.chain.tip
        if rec.made > tip + fx.knobs["made_ahead"]:
            return "made is more than %d blocks above the tip" % fx.knobs["made_ahead"]
        if rec.type == "request":
            ef = fx.newest
            if ef is None:
                return "no file accepted yet"
            row = ef.users.get(rec.uid)
            if row is None:
                return "user ID not in the file"
            if not shows_code(row.name, rec.addr):
                return "code not seen yet"
        else:
            U = fx.chain.state().sci.users.get(rec.uid)
            if U is None or U.addr != rec.addr:
                return "user ID does not pay that address"
            if U.move_to == ZERO32:
                return "no waiting move"
        return None

    # ------------------------------------------------------------ hand in
    def submit(self, rtype, raw, sender, source="wallet"):
        """Returns a future that gets the result dict. Checks that need no signature run at once."""
        fut = asyncio.get_event_loop().create_future()
        try:
            rec = get_rec(rtype, raw)
        except (CodecError, ValueError) as e:
            self._finish(fut, None, rtype, 0, sender, "refused", "layout: %s" % e)
            return fut
        if source == "wallet":
            self.sender_uids[sender].add(rec.uid)
        cur = self.held[rtype].get(rec.uid)
        asd = self.aside[rtype].get(rec.uid)
        if (cur is not None and cur.h == rec.h) or (asd is not None and asd.h == rec.h):
            self._finish(fut, rec, rtype, rec.uid, sender, "known", "already held")
            return fut
        why = self.cheap(rec)
        if why:
            self._finish(fut, rec, rtype, rec.uid, sender, "refused", why)
            return fut
        q = self.queues[rtype]
        dq = q.get(sender)
        limit = self.fx.knobs["per_sender_queue"] if source == "wallet" else 100000
        if dq is None:
            dq = q[sender] = collections.deque()
        if not dq:
            self.rr[rtype].append(sender)
        dq.append((rec, fut, source))
        while len(dq) > limit:           # SPEC-Q: the oldest waiting record of a full sender goes (newest is served first)
            old, ofut, _ = dq.popleft()
            self._finish(ofut, old, rtype, old.uid, sender, "refused", "too many waiting records of this sender")
        self.wake.set()
        return fut

    def _next(self):
        for name in ("keep", "request"):       # keep records are checked before requests
            rr = self.rr[name]
            while rr:
                s = rr.popleft()
                dq = self.queues[name].get(s)
                if not dq:
                    continue
                item = dq.pop()                 # of one sender the newest first
                if dq:
                    rr.append(s)                # one record per sender per turn
                else:
                    del self.queues[name][s]
                return name, s, item
        return None

    async def worker(self):
        while True:
            nxt = self._next()
            if nxt is None:
                self.wake.clear()
                await self.wake.wait()
                continue
            name, sender, (rec, fut, source) = nxt
            try:
                self._process(rec, fut, sender, source)
            except Exception:
                import traceback
                traceback.print_exc()
                self._finish(fut, rec, rec.type, rec.uid, sender, "refused", "internal error")
            await asyncio.sleep(0)

    def _process(self, rec, fut, sender, source):
        why = self.cheap(rec)
        if why:
            return self._finish(fut, rec, rec.type, rec.uid, sender, "refused", why)
        if not rec.valid(self.fx.params):
            return self._finish(fut, rec, rec.type, rec.uid, sender, "refused", "bad signature")
        res, reason = self._take(rec)
        self._finish(fut, rec, rec.type, rec.uid, sender, res, reason)

    def _take(self, rec):
        """A record that passed everything: set it aside if it is a block ahead, else hold it. Passes it on once."""
        tip = self.fx.chain.tip
        reason = ""
        if rec.made > tip:
            cur = self.aside[rec.type].get(rec.uid)
            if cur is None or better(rec, cur):
                self.aside[rec.type][rec.uid] = rec
            res, reason = "set_aside", "made is above the tip"
        else:
            cur = self.held[rec.type].get(rec.uid)
            if cur is None or better(rec, cur):
                self.held[rec.type][rec.uid] = rec
                res = "taken"
            else:
                res, reason = "known", "a better record is held"
        self.dirty = True
        self._pass_on(rec)
        return res, reason

    def _pass_on(self, rec):
        if rec.h in self.passed:
            return
        self.passed[rec.h] = None
        if len(self.passed) > 100000:
            self.passed = dict(itertools.islice(self.passed.items(), len(self.passed) - 50000, None))
        self.fx.send_all("/oracle/records", {"records": [rec.wire()]})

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

    def _finish(self, fut, rec, rtype, uid, sender, res, reason):
        self.fx.ev("record", type=rtype, user_id=uid, result=res, reason=reason, sender=sender)
        if fut is not None and not fut.done():
            fut.set_result({"result": res, "reason": reason})

    # ------------------------------------------------------------ tip and file changes
    def on_tip(self, prune_keeps=True):
        """Check again the records set aside whose made the tip has reached; delete what 10.3 says."""
        tip = self.fx.chain.tip
        for rtype in ("request", "keep"):
            for uid, rec in list(self.aside[rtype].items()):
                if rec.made <= tip:
                    del self.aside[rtype][uid]
                    self.dirty = True
                    if self.cheap(rec) is None and rec.valid(self.fx.params):
                        self._take(rec)
        self.sweep(prune_keeps=prune_keeps)

    def sweep(self, prune_keeps=True):
        fx = self.fx
        tip = fx.chain.tip
        ef = fx.newest
        for uid, rec in list(self.held["request"].items()):
            gone = rec.made + fx.knobs["request_life_blocks"] + fx.params.SNAP_AGE_BLOCKS < tip
            if not gone and ef is not None:
                row = ef.users.get(uid)
                gone = row is None or not shows_code(row.name, rec.addr)
            if gone:
                del self.held["request"][uid]
                self.dirty = True
        if prune_keeps and tip >= self.max_tip and tip >= self.keep_prune_floor:
            S = fx.chain.state().sci
            for uid, rec in list(self.held["keep"].items()):
                if getattr(rec, "made", 0) > tip:
                    continue
                U = S.users.get(uid)
                if U is None or U.addr != rec.addr:
                    del self.held["keep"][uid]
                    self.dirty = True
        for uid, rec in list(self.aside["request"].items()):
            if ef is not None:
                row = ef.users.get(uid)
                if row is None or not shows_code(row.name, rec.addr):
                    del self.aside["request"][uid]
                    self.dirty = True

    # ------------------------------------------------------------ disk
    def save(self):
        out = []
        for st, d in (("held", self.held), ("aside", self.aside)):
            for rtype in ("request", "keep"):
                for rec in d[rtype].values():
                    out.append({"state": st, "type": rtype, "hex": rec.raw.hex()})
        payload = {"max_tip": self.max_tip, "max_tip_id": self.max_tip_id,
                   "keep_prune_floor": self.keep_prune_floor, "records": out}
        tmp = self.path + ".tmp"
        with open(tmp, "w") as f:
            json.dump(payload, f)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, self.path)
        _sync_dir(self.path)
        self.dirty = False

    def load(self):
        try:
            raw = json.load(open(self.path))
        except (OSError, ValueError):
            return
        if isinstance(raw, dict):
            mt = raw.get("max_tip", 0)
            if isinstance(mt, int) and not isinstance(mt, bool) and mt > self.max_tip:
                self.max_tip = mt
                mti = raw.get("max_tip_id", "")
                if isinstance(mti, str):
                    self.max_tip_id = mti
            kpf = raw.get("keep_prune_floor", 0)
            if isinstance(kpf, int) and not isinstance(kpf, bool) and kpf > self.keep_prune_floor:
                self.keep_prune_floor = kpf
            data = raw.get("records", [])
        elif isinstance(raw, list):
            data = raw
        else:
            return
        if not isinstance(data, list):
            return
        for it in data:
            try:
                if not isinstance(it, dict) or it.get("state") not in ("held", "aside"):
                    continue
                rec = get_rec(it["type"], bytes.fromhex(it["hex"]))
                d = self.held if it["state"] == "held" else self.aside
            except Exception:
                continue
            cur = d[rec.type].get(rec.uid)
            if cur is None or better(rec, cur):
                d[rec.type][rec.uid] = rec
            self.passed[rec.h] = None

    async def flusher(self):
        while True:
            await asyncio.sleep(0.5)
            if self.dirty:
                try:
                    self.save()
                except OSError:
                    pass
