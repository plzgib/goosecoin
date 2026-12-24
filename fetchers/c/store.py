"""08 section 10.3: taking records from wallets and oracles, per-sender queues, setting aside, holding one
request and one keep record per user ID, deleting, and the disk."""
import asyncio
import collections
import ipaddress
import json
import os
import sys
import traceback

from goose3.errors import CodecError
from goose3.state import ZERO32

from .. import wire
from .recs import better, get_rec
from .xmlread import shows_code


def to_stderr(text=None):
    """One line, or without text the traceback of the current error. stderr can be a file on a full disk: that
    must not end the task that reports."""
    try:
        if text is None:
            traceback.print_exc()
        else:
            print(text, file=sys.stderr, flush=True)
    except OSError:
        pass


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
        self.passed = set()                          # hashes already passed on to the other oracles
        self.queues = {"keep": {}, "request": {}}    # sender -> deque of (Rec, future)
        self.rr = {"keep": collections.deque(), "request": collections.deque()}
        self.wake = asyncio.Event()
        self.sender_uids = collections.defaultdict(set)   # for the abuse report
        self.highest = 0                             # the highest tip seen, also before a restart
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
        except (CodecError, ValueError, TypeError) as e:
            if rtype not in ("request", "keep"):
                rtype = "unknown"            # the caller's own text stays out of the log
            self._finish(fut, None, rtype, 0, sender, "refused", "layout: %s" % e)
            return fut
        if source == "wallet":
            wire.note_uid(self.sender_uids, sender, rec.uid)
        cur = self.held[rtype].get(rec.uid)
        asd = self.aside[rtype].get(rec.uid)
        if (cur is not None and cur.h == rec.h) or (
                asd is not None and asd.h == rec.h and rec.made > self.fx.chain.tip):
            # one set aside although its `made` is reached (see on_tip) is tested again when it comes again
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
                to_stderr()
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
        self.passed.add(rec.h)
        if len(self.passed) > 100000:
            self.passed = set(list(self.passed)[50000:])
        self.fx.send_all("/oracle/records", {"records": [rec.wire()]})

    def _finish(self, fut, rec, rtype, uid, sender, res, reason):
        self.fx.ev("record", type=rtype, user_id=uid, result=res, reason=reason, sender=sender)
        if fut is not None and not fut.done():
            fut.set_result({"result": res, "reason": reason})

    # ------------------------------------------------------------ tip and file changes
    def on_tip(self):
        """Check again the records set aside whose made the tip has reached; delete what 10.3 says."""
        fx = self.fx
        tip = fx.chain.tip
        life = fx.knobs["request_life_blocks"] + fx.params.SNAP_AGE_BLOCKS
        # what would be refused only because the copy is short, or because there is no file yet, stays aside
        ready = {"request": lambda r: fx.newest is not None or r.made + life < tip,
                 "keep": lambda r: self._caught_up() or self.cheap(r) is None}
        for rtype in ("request", "keep"):
            for uid, rec in list(self.aside[rtype].items()):
                if rec.made <= tip and ready[rtype](rec):
                    del self.aside[rtype][uid]
                    self.dirty = True
                    if self.cheap(rec) is None and rec.valid(fx.params):
                        self._take(rec)
        self.sweep()

    def _caught_up(self):
        """A copy that is short for a while (a restart, a reset, a node that syncs again) does not show the user's
        link yet: no keep goes before the copy has caught up."""
        return self.fx.chain.synced and self.fx.chain.tip >= self.highest

    def sweep(self):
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
        caught_up = self._caught_up()
        if tip > self.highest:
            self.highest = tip
            self.dirty = True
        S = fx.chain.state().sci
        for uid, rec in list(self.held["keep"].items()):
            U = S.users.get(uid)
            if caught_up and rec.made <= tip and (U is None or U.addr != rec.addr):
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
        out = [{"highest": self.highest}]
        for st, d in (("held", self.held), ("aside", self.aside)):
            for rtype in ("request", "keep"):
                for rec in d[rtype].values():
                    out.append({"state": st, "type": rtype, "hex": rec.raw.hex()})
        tmp = self.path + ".tmp"
        try:
            with open(tmp, "w") as f:
                json.dump(out, f)
                f.flush()
                os.fsync(f.fileno())          # on the disk before it replaces the old file
            os.replace(tmp, self.path)
        except Exception:
            try:
                os.remove(tmp)                # the half-written copy must not keep the disk full
            except OSError:
                pass
            raise
        self.dirty = False

    def load(self):
        try:
            data = json.load(open(self.path))
        except (OSError, ValueError):
            return
        for it in data:
            try:
                if "highest" in it:
                    h = it["highest"]
                    self.highest = h if type(h) is int and h >= 0 else 0
                    continue
                rec = get_rec(it["type"], bytes.fromhex(it["hex"]))
                d = self.held if it["state"] == "held" else self.aside
                if not rec.valid(self.fx.params):
                    continue
            except Exception:
                continue
            cur = d[rec.type].get(rec.uid)
            if cur is None or better(rec, cur):
                d[rec.type][rec.uid] = rec
            self.passed.add(rec.h)

    async def flusher(self):
        failed = False
        while True:
            await asyncio.sleep(0.5)
            if self.dirty:
                try:
                    self.save()
                    failed = False
                except OSError as e:
                    if not failed:                   # the first failure of a run
                        to_stderr("fetcher c: the held records could not be saved: %r" % e)
                    failed = True
