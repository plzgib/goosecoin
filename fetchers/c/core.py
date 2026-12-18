"""Fetcher C: the oracle of 08 section 9, one asyncio event loop."""
import asyncio
import hashlib
import json
import os
import sys
import time
from email.utils import parsedate_to_datetime

from goose3 import crypto, get_params
from goose3.codec import Snapshot, _Reader, _frame_snapshot
from goose3.errors import BlockError, CodecError
from goose3.science import check_snapshot
from goose3.state import ZERO32

from .. import wire
from . import snapbuild
from .chainview import ChainView
from .net import Server, http
from .recs import get_rec
from .store import Store, sender_key
from .xmlread import XmlRefused, read_update_time, read_users

DEFAULT_KNOBS = {
    "ready_delay": 1200, "turn_length": 300, "copy_life": 300, "export_period": 14400, "fetch_every": 120,
    "future_limit": 600, "base_step": 120, "base_depth": 12, "request_life_blocks": 40320, "made_ahead": 12,
    "per_sender_queue": 4, "fixed_set": True,
}


class Clock:
    def __init__(self, c):
        self.v0, self.r0, self.scale, self.skew = c["v0"], c["r0"], c["scale"], c.get("skew", 0.0)

    def now(self):
        return self.v0 + (time.time() - self.r0) * self.scale + self.skew


class ExportFile:
    def __init__(self, export_time, file_hash, users, user_lm, ready_time, accepted):
        self.export_time, self.file_hash, self.users = export_time, file_hash, users
        self.user_lm, self.ready_time, self.accepted = user_lm, ready_time, accepted
        self.ready_logged = False


class Copy:
    """The fixed set of records of one turn (08 section 9, The records of a build)."""

    def __init__(self, role, proposer, E, t, taken, fixed):
        self.role, self.proposer, self.E, self.t, self.taken = role, proposer, E, t, taken
        self.fixed = fixed                 # hash -> Rec
        self.extra = {}                    # hash -> Rec: sent to us by the proposer, or came with an answer
        self.sent_ids, self.sent_recs = set(), set()      # signer: what its answers carried already
        self.dead = False


class Proposal:
    def __init__(self, body, arrived, frm=None):
        self.E, self.t = int(body["export_time"]), int(body["t"])
        self.frm = frm
        self.core = bytes.fromhex(body["core"])
        self.sig = bytes.fromhex(body["sig"])
        self.b_hash = bytes.fromhex(body["b_hash"])
        self.recs, self.bad = [], False
        for r in body.get("records", []):
            try:
                self.recs.append(get_rec(r["type"], bytes.fromhex(r["hex"])))
            except Exception:
                self.bad = True
        self.core_bad = False
        try:
            self.core_E, self.base, self.file_hash, self.confirms, self.entries = snapbuild.parse_core(self.core)
        except ValueError:
            self.core_bad = True
        self.arrived = arrived
        self.proposer = None
        self.item1 = False
        self.copy = None
        self.done = False
        self.last = None


class ProposerTurn:
    def __init__(self, E, t, copy):
        self.E, self.t, self.copy = E, t, copy
        self.base = None
        self.base_id = None
        self.last_core = None
        self.proposed = set()              # every core this turn sent out: an answer names one of them
        self.sent = {}                     # peer -> hashes of records sent for answers


class Finished:
    def __init__(self, snap, core, mine):
        self.snap, self.core, self.E = snap, core, snap.export_time
        self.handed = None
        self.mine = mine


class Fetcher:
    def __init__(self, conf):
        self.conf = conf
        self.position = int(conf["position"])
        self.knobs = dict(DEFAULT_KNOBS)
        self.knobs.update(conf.get("knobs", {}))
        self.clock = Clock(conf["clock"])
        ov = dict(conf.get("params_overrides", {}))
        self.params = get_params(conf.get("net", "goosecoin-3-test"), genesis_time=conf["genesis_time"], **ov)
        self.pk, self.sk = crypto.wallet_keys(bytes.fromhex(conf["secret_hex"]))
        self.peers = {int(k): v for k, v in conf["peers"].items()}
        os.makedirs(conf["data_dir"], exist_ok=True)
        self.events = open(os.path.join(conf["data_dir"], "events.jsonl"), "a", buffering=1)
        self.chain = ChainView(self.params, conf["node"], conf.get("view", ""))
        self.store = Store(self)
        self.files = {}                    # export_time -> ExportFile
        self.newest = None
        self.pturn = None
        self.scopies = {}                  # proposer position -> Copy
        self.pending = []
        self.sigs = {}                     # core -> {position: sig}
        self.signed = set()
        self.fin = {}                      # core -> Finished
        self.pending_snaps = {}            # core -> Snapshot received while chain lagged behind base_height
        self.abuse_done = set()
        self.tasks = set()
        self.last_tip = None

    # ------------------------------------------------------------ helpers
    def now(self):
        return self.clock.now()

    def ev(self, name, **kw):
        d = {"ev": name, "vt": self.now()}
        d.update(kw)
        self.events.write(json.dumps(d) + "\n")

    def spawn(self, coro):
        t = asyncio.get_event_loop().create_task(coro)
        self.tasks.add(t)
        t.add_done_callback(self.tasks.discard)

    async def _post(self, url, obj, headers=None):
        if headers is None:
            headers = {"X-Goose-From": str(self.position)}      # the node: nothing to sign
        try:
            await http("POST", url, json.dumps(obj).encode(), headers, timeout=8, limit=65536)
        except Exception:
            pass                            # one-way: never wait for or care about a peer

    def send_to(self, pos, path, obj):
        """One message to oracle pos, signed for the wire (PROTOCOL.md 3a)."""
        if pos in self.peers:
            hdr = wire.sign_headers(self.params, self.sk, self.position, pos, path, obj)
            self.spawn(self._post(self.peers[pos] + path, obj, hdr))

    def send_all(self, path, obj):
        for pos in self.peers:
            if pos != self.position:
                self.send_to(pos, path, obj)

    def oracle_set(self):
        return self.chain.state().sci.oracles_at(self.chain.tip + 1)

    def sha3(self, b):
        return hashlib.sha3_256(b).hexdigest()

    def snap_time(self):
        return max(int(self.now()), self.chain.tip_time + 1)

    # ------------------------------------------------------------ files (08 section 9, Fetch)
    async def files_once(self):
        k = self.conf["kessler"].rstrip("/")
        st, hd, body = await http("GET", k + "/stats/tables.xml", limit=wire.MAX_TABLES_FILE)
        if st != 200:
            return
        tables_lm = parsedate_to_datetime(hd["last-modified"]).timestamp()
        try:
            ut = read_update_time(body)
        except XmlRefused:
            return
        if ut > self.now() + self.knobs["future_limit"]:
            return
        if self.newest is not None and ut <= self.newest.export_time:
            return
        st, hd, gz = await http("GET", k + "/stats/user.gz", timeout=60, limit=wire.MAX_USER_GZ)
        if st != 200:
            return
        user_lm = parsedate_to_datetime(hd["last-modified"]).timestamp()
        if user_lm < tables_lm:
            return                          # still being written: try again later
        try:
            data = wire.gunzip(gz)
            users = read_users(data)
        except (XmlRefused, OSError, EOFError, ValueError):
            return
        fh = hashlib.sha3_256(data).digest()
        ef = ExportFile(ut, fh, users, user_lm, user_lm + self.knobs["ready_delay"], self.now())
        self.files[ut] = ef
        self.newest = ef
        for old in [e for e in self.files if e < ut - 4 * 14400]:
            del self.files[old]
        self.ev("files", export_time=ut, file_hash=fh.hex(), users_in_file=len(users))
        self.store.sweep()
        self.process_pending()

    async def files_loop(self):
        while True:
            try:
                await self.files_once()
            except Exception:
                pass
            await asyncio.sleep(self.knobs["fetch_every"] / self.clock.scale)

    # ------------------------------------------------------------ chain
    async def chain_loop(self):
        while True:
            try:
                if await self.chain.sync():
                    self.on_tip()
            except Exception:
                import traceback
                traceback.print_exc()
            await asyncio.sleep(0.25)

    def on_tip(self):
        self.store.on_tip()
        self.rehand()
        self.proposer_work()
        self.process_pending()

    # ------------------------------------------------------------ records of a turn
    def turn_recs(self, copy):
        if self.knobs["fixed_set"]:
            return list(copy.fixed.values()) + list(copy.extra.values())
        live = {r.h: r for r in self.store.all_held()}
        live.update(copy.extra)
        return list(live.values())

    def build_for(self, ef, base, recs):
        SB = self.chain.state(base)
        b = snapbuild.build_snapshot(self.params, self.knobs["request_life_blocks"], ef.export_time, ef.file_hash,
                                     ef.users, base, SB, self.chain.tip, recs)
        if ef.export_time not in self.abuse_done:
            self.abuse_done.add(ef.export_time)
            top = sorted(((s, len(u)) for s, u in self.store.sender_uids.items()), key=lambda x: (-x[1], x[0]))[:5]
            self.ev("abuse", export_time=ef.export_time, first_links=len(b.first_links),
                    first_links_low_credit=sum(1 for c in b.first_links if ef.users[c.uid].milli < 1_000_000),
                    moves_waiting=sum(1 for u in SB.sci.users.values() if u.move_to != ZERO32),
                    top_senders=[[s, n] for s, n in top])
            self.store.sender_uids.clear()
        return b

    # ------------------------------------------------------------ finished snapshots
    def passes(self, snap):
        try:
            check_snapshot(self.params, self.chain.state(), snap, self.chain.tip + 1, self.snap_time(),
                           verify_sigs=False)
            return True
        except BlockError:
            return False

    def finished_passing(self, E):
        return any(f.E == E and self.passes(f.snap) for f in self.fin.values())

    def add_sig(self, core, pos, sig, verified=False):
        if core in self.fin:
            return
        k, keys = self.oracle_set()
        if not (0 <= pos < len(keys)):
            return
        try:
            snapbuild.parse_core(core)
        except ValueError:
            return
        if not verified and not crypto.verify(keys[pos], self.params.CHAIN_ID + core, self.params.CTX_SNAP, sig):
            return
        self.sigs.setdefault(core, {})[pos] = sig
        unfinished = [c for c in self.sigs if c not in self.fin]
        if len(unfinished) > 64:
            drop_n = len(unfinished) - 32
            for _, c in sorted(enumerate(unfinished), key=lambda x: (len(self.sigs[x[1]]), x[0]))[:drop_n]:
                if c != core:
                    del self.sigs[c]
        self.try_finish(core)

    def try_finish(self, core):
        if core in self.fin:
            return
        k, keys = self.oracle_set()
        d = {p: s for p, s in self.sigs.get(core, {}).items() if p < len(keys)}
        if len(d) < k:
            return
        E, base, fh, confirms, entries = snapbuild.parse_core(core)
        poss = sorted(d)
        snap = Snapshot(E, base, confirms, entries, sum(1 << p for p in poss), [d[p] for p in poss], fh)
        assert snap.core == core
        f = Finished(snap, core, True)
        self.fin[core] = f
        self.sigs.pop(core, None)
        self.ev("finished", export_time=E, core_sha3=self.sha3(core), signers=snap.signers,
                confirms=len(confirms), entries=len(entries))
        self.hand_in(f)
        self.send_all("/oracle/snapshot", {"hex": snap.encode().hex()})

    def hand_in(self, f):
        f.handed = self.chain.tip
        self.spawn(self._post(self.conf["node"].rstrip("/") + "/snapshot", {"hex": f.snap.encode().hex()}))
        self.ev("handed_in", export_time=f.E, core_sha3=self.sha3(f.core))

    def rehand(self):
        # Retry any finished snapshots received while this fetcher's chain view lagged behind base_height.
        for core, snap in list(self.pending_snaps.items()):
            if core in self.fin:
                del self.pending_snaps[core]
                continue
            try:
                check_snapshot(self.params, self.chain.state(), snap, self.chain.tip + 1, self.snap_time())
            except BlockError:
                if snap.export_time <= self.chain.last_export():
                    del self.pending_snaps[core]
                continue
            del self.pending_snaps[core]
            f = Finished(snap, core, False)
            f.handed = None
            self.fin[core] = f
            self.sigs.pop(core, None)
        for f in list(self.fin.values()):
            if f.handed is None or self.chain.tip - f.handed >= 3:
                if self.passes(f.snap):
                    self.hand_in(f)

    def on_snapshot(self, body):
        r = _Reader(bytes.fromhex(body["hex"]))
        snap = _frame_snapshot(r)
        if r.pos != r.end:
            return
        try:
            check_snapshot(self.params, self.chain.state(), snap, self.chain.tip + 1, self.snap_time())
        except BlockError:
            if snap.base_height > self.chain.tip and snap.core not in self.fin:
                self.pending_snaps[snap.core] = snap
                while len(self.pending_snaps) > 16:
                    self.pending_snaps.pop(next(iter(self.pending_snaps)))
            return
        if snap.core not in self.fin:
            f = Finished(snap, snap.core, False)
            f.handed = self.chain.tip
            self.fin[snap.core] = f
            self.sigs.pop(snap.core, None)

    def on_signature(self, body):
        self.add_sig(bytes.fromhex(body["core"]), int(body["position"]), bytes.fromhex(body["sig"]))

    # ------------------------------------------------------------ turns (08 section 9, Propose)
    def tick(self):
        now = self.now()
        for pos, c in list(self.scopies.items()):
            if now >= c.taken + self.knobs["copy_life"]:
                c.dead = True
                del self.scopies[pos]
                self.ev("copy_dropped", export_time=c.E, t=c.t, proposer=pos, why="life")
        self.pending = [p for p in self.pending if not p.done and not (p.copy is not None and p.copy.dead)
                        and now - p.arrived <= 3 * self.knobs["copy_life"]]
        ef = self.newest
        if ef is None or self.chain.last_export() >= ef.export_time or now < ef.ready_time:
            if ef is not None and self.chain.last_export() >= ef.export_time:
                self.pturn = None
            return
        if not ef.ready_logged:
            ef.ready_logged = True
            self.ev("ready", export_time=ef.export_time)
            self.process_pending()
        t = int((now - ef.ready_time) // self.knobs["turn_length"])
        k, keys = self.oracle_set()
        n = len(keys)
        mine = (ef.export_time // self.knobs["export_period"] + t) % n == self.position
        if not mine:
            self.pturn = None
            return
        if self.pturn is None or (self.pturn.E, self.pturn.t) != (ef.export_time, t):
            fixed = {r.h: r for r in self.store.all_held()}
            self.pturn = ProposerTurn(ef.export_time, t, Copy("proposer", self.position, ef.export_time, t, now, fixed))
            self.ev("copy", role="proposer", export_time=ef.export_time, t=t, proposer=self.position, records=len(fixed))
            self.proposer_work()

    def proposer_work(self, back_to=None, ids=None):
        pt = self.pturn
        ef = self.newest
        if pt is None or ef is None or pt.E != ef.export_time:
            return
        if self.finished_passing(pt.E):
            return
        ch = self.chain
        if pt.base is not None:
            if (ch.id_at(pt.base) != pt.base_id or ch.flagged_above(pt.base)
                    or ch.tip - pt.base < self.knobs["base_depth"]
                    or ch.tip - pt.base >= self.params.SNAP_AGE_BLOCKS):
                pt.base = None
        if pt.base is None:
            b = ch.choose_base(self.knobs["base_step"], self.knobs["base_depth"])
            if b is None:
                return
            pt.base, pt.base_id = b, ch.id_at(b)
        recs = self.turn_recs(pt.copy)
        b = self.build_for(ef, pt.base, recs)
        core = b.core
        if back_to is None:
            if core == pt.last_core:
                return
            targets = [p for p in self.peers if p != self.position]
        else:
            targets = [back_to]
        out = {r.h: r for r in b.behind}
        if back_to is not None:
            sent = pt.sent.setdefault(back_to, set())
            for r in recs:
                if r.uid in (ids or ()) and r.h not in sent:
                    out[r.h] = r
                    sent.add(r.h)
        sig = crypto.sign(self.sk, self.params.CHAIN_ID + core, self.params.CTX_SNAP)
        pt.last_core = core
        pt.proposed.add(core)
        self.add_sig(core, self.position, sig, verified=True)
        msg = {"export_time": pt.E, "t": pt.t, "core": core.hex(), "sig": sig.hex(), "b_hash": pt.base_id.hex(),
               "records": [r.wire() for r in out.values()]}
        for p in targets:
            self.send_to(p, "/oracle/proposal", msg)
        self.ev("propose", export_time=pt.E, t=pt.t, base_height=pt.base, core_sha3=self.sha3(core),
                confirms=len(b.confirms), entries=len(b.entries), to=targets)

    def on_answer(self, body, frm):
        pt = self.pturn
        if pt is None or frm is None or frm == self.position or frm not in self.peers:
            return
        if (int(body["export_time"]), int(body["t"])) != (pt.E, pt.t):
            return
        if bytes.fromhex(body["core"]) not in pt.proposed:
            return                         # an answer counts only for a core this turn proposed
        for r in body.get("records", []):
            try:
                rec = get_rec(r["type"], bytes.fromhex(r["hex"]))
            except Exception:
                continue
            pt.copy.extra[rec.h] = rec
            self.store.submit(rec.type, rec.raw, "oracle:%d" % frm, source="oracle")
        self.proposer_work(back_to=frm, ids=set(int(x) for x in body.get("user_ids", [])))

    # ------------------------------------------------------------ check and sign
    def on_proposal(self, body, frm=None):
        pr = Proposal(body, self.now(), frm=frm)
        self.pending.append(pr)
        if len(self.pending) > 200:
            self.pending = self.pending[-200:]
        self.check_proposal(pr)

    def process_pending(self):
        for pr in list(self.pending):
            self.check_proposal(pr)

    def _check_ev(self, pr, result, item=None, ids=None):
        key = (result, item, tuple(ids) if ids else None)
        if pr.last != key:
            pr.last = key
            fields = dict(export_time=pr.E, t=pr.t, proposer=pr.proposer, core_sha3=self.sha3(pr.core),
                          result=result, item=item)
            if ids is not None:
                fields["user_ids"] = sorted(ids)
            self.ev("check", **fields)
        if result == "drop":
            pr.done = True

    def check_proposal(self, pr):
        if pr.done:
            return
        now = self.now()
        ch = self.chain
        if pr.core_bad or pr.core_E != pr.E:
            return self._check_ev(pr, "drop", 1)
        newest = self.newest
        if newest is not None and newest.export_time > pr.E:
            return self._check_ev(pr, "drop", 2)            # accepted a newer export: stop for an older one
        if ch.last_export() >= pr.E:
            return self._check_ev(pr, "drop", None)         # the turns of this export have ended
        ef = self.files.get(pr.E)
        if ef is None or now < ef.ready_time:               # not ready for that export itself
            return self._check_ev(pr, "wait", 2)
        k, keys = self.oracle_set()
        n = len(keys)
        # item 1
        if not pr.item1:
            pos = (pr.E // self.knobs["export_period"] + pr.t) % n
            if pos == self.position or (pr.frm is not None and pr.frm != pos) \
                    or not crypto.verify(keys[pos], self.params.CHAIN_ID + pr.core,
                                         self.params.CTX_SNAP, pr.sig):
                return self._check_ev(pr, "drop", 1)
            c = self.scopes_get(pos, pr.E, pr.t, now)
            if c is None:
                return self._check_ev(pr, "drop", 1)
            pr.proposer, pr.item1 = pos, True
            pr.copy = c
            for rec in pr.recs:
                c.extra[rec.h] = rec
                self.store.submit(rec.type, rec.raw, "oracle:%d" % pos, source="oracle")
            self.add_sig(pr.core, pos, pr.sig, verified=True)
        c = pr.copy
        if c.dead or self.scopies.get(pr.proposer) is not c:
            return self._check_ev(pr, "drop", None)
        # item 2
        if ef.file_hash != pr.file_hash:
            return self._check_ev(pr, "drop", 2)
        # item 3
        base = pr.base
        if base % self.knobs["base_step"] != 0 or base < self.params.GENESIS_HEIGHT:
            return self._check_ev(pr, "drop", 3)
        tip = ch.tip
        if base > tip or ch.id_at(base) != pr.b_hash:
            return self._check_ev(pr, "wait", 3)
        if tip - base < self.knobs["base_depth"] or tip - base >= self.params.SNAP_AGE_BLOCKS:
            return self._check_ev(pr, "wait", 3)
        if ch.flagged_above(base):
            return self._check_ev(pr, "wait", 3)
        # item 4
        if pr.bad or any(r.made > tip or not r.valid(self.params) for r in pr.recs):
            return self._check_ev(pr, "wait", 4)
        # item 5. 08 §9 Check and sign (g, 2026-11-30, closes Q3b-2): a keep record this oracle holds
        # now for a user whose waiting move the proposal completes joins the records of the turn, also
        # when it came after the copy was taken. The build then differs and the answer carries it.
        SB = ch.state(base)
        for u, a, how in pr.confirms:
            U = SB.sci.user(u) if how == 0 else None
            if U is None or U.move_to != a:
                continue
            kr = self.store.held["keep"].get(u)
            if (kr is not None and kr.h not in c.extra and kr.h not in c.fixed and kr.made <= tip
                    and kr.made >= U.move_at - self.params.REBIND_BLOCKS and kr.addr == U.addr):
                c.extra[kr.h] = kr
                self.ev("keep_added", export_time=pr.E, t=pr.t, proposer=pr.proposer, user_id=u)
        # item 5
        recs = self.turn_recs(c)
        mine = self.build_for(ef, base, recs)
        if mine.core == pr.core:
            if pr.core not in self.signed:
                self.signed.add(pr.core)
                sig = crypto.sign(self.sk, self.params.CHAIN_ID + pr.core, self.params.CTX_SNAP)
                self.add_sig(pr.core, self.position, sig, verified=True)
                self.send_all("/oracle/signature", {"core": pr.core.hex(), "position": self.position, "sig": sig.hex()})
                self.ev("signed", export_time=pr.E, t=pr.t, proposer=pr.proposer, core_sha3=self.sha3(pr.core))
            pr.done = True
            return self._check_ev(pr, "signed", None)
        theirs_c = {u: (a, h) for u, a, h in pr.confirms}
        mine_c = {u: (a, h) for u, a, h in mine.confirms}
        theirs_e = {u: (m, tm) for u, m, tm in pr.entries}
        mine_e = {u: (m, tm) for u, m, tm in mine.entries}
        ids = {u for u in set(theirs_c) | set(mine_c) if theirs_c.get(u) != mine_c.get(u)}
        ids |= {u for u in set(theirs_e) | set(mine_e) if theirs_e.get(u) != mine_e.get(u)}
        rs = [r for r in recs if r.uid in ids]
        new_ids = ids - c.sent_ids
        new_recs = [r for r in rs if r.h not in c.sent_recs]
        if new_ids or new_recs:
            c.sent_ids |= ids
            c.sent_recs |= {r.h for r in new_recs}
            self.send_to(pr.proposer, "/oracle/answer", {"export_time": pr.E, "t": pr.t, "core": pr.core.hex(),
                                                         "user_ids": sorted(ids), "records": [r.wire() for r in new_recs]})
            return self._check_ev(pr, "answer", 5, ids)
        return self._check_ev(pr, "wait", 5)

    def scopes_get(self, pos, E, t, now):
        """The signer's copy for this proposer: taken when a proposal passed item 1 and there is none for this
        export_time and t; a copy it had for that proposer is dropped only when the incoming turn is newer."""
        c = self.scopies.get(pos)
        if c is not None and (c.E, c.t) == (E, t):
            return c
        if c is not None and (E, t) < (c.E, c.t):
            return None
        if c is not None:
            c.dead = True
            self.ev("copy_dropped", export_time=c.E, t=c.t, proposer=pos, why="replaced")
        fixed = {r.h: r for r in self.store.all_held()}
        c = Copy("signer", pos, E, t, now, fixed)
        self.scopies[pos] = c
        self.ev("copy", role="signer", export_time=E, t=t, proposer=pos, records=len(fixed))
        return c

    # ------------------------------------------------------------ http
    async def handle(self, method, path, query, headers, body, peer):
        if method == "GET" and path == "/status":
            return 200, self.status()
        if method != "POST":
            return 404, {"error": "no route"}
        if path == "/submit":
            obj = json.loads(body)
            sender = sender_key(wire.client_address(self.conf, lambda n: headers.get(n.lower()), peer))
            fut = self.store.submit(obj.get("type", ""), bytes.fromhex(obj.get("hex", "")), sender)
            try:
                return 200, await asyncio.wait_for(asyncio.shield(fut), 5)
            except asyncio.TimeoutError:
                return 200, {"result": "queued", "reason": "waiting for the signature check"}
        if path.startswith("/oracle/"):
            # PROTOCOL.md 3a: the sender is the oracle whose key signed the message, never a bare header
            obj = json.loads(body)
            _, keys = self.oracle_set()
            frm = wire.verified_sender(self.params, keys, self.position, path, obj,
                                       headers.get("x-goose-from"), headers.get("x-goose-wire"))
            if frm is None or frm not in self.peers:
                return 403, {"error": "not signed by an oracle of the list"}
            fn = {"/oracle/proposal": lambda: self.on_proposal(obj, frm),
                  "/oracle/answer": lambda: self.on_answer(obj, frm),
                  "/oracle/signature": lambda: self.on_signature(obj),
                  "/oracle/snapshot": lambda: self.on_snapshot(obj),
                  "/oracle/records": lambda: self.on_records(obj, frm)}.get(path)
            if fn is None:
                return 404, {"error": "no route"}
            asyncio.get_event_loop().call_soon(self._safe, fn)
            return 200, {"queued": True}
        return 404, {"error": "no route"}

    def _safe(self, fn):
        try:
            fn()
        except Exception:
            import traceback
            traceback.print_exc()

    def on_records(self, obj, frm):
        for r in obj.get("records", []):
            self.store.submit(r["type"], bytes.fromhex(r["hex"]), "oracle:%d" % frm, source="oracle")

    def status(self):
        ef = self.newest
        return {"position": self.position, "tip": self.chain.tip,
                "newest_export": ef.export_time if ef else 0,
                "ready": bool(ef and self.now() >= ef.ready_time),
                "held": self.store.counts(), "set_aside": self.store.aside_count(),
                "finished": [{"export_time": f.E, "core_sha3": self.sha3(f.core),
                              "signers": bin(f.snap.signers).count("1"), "signers_mask": f.snap.signers}
                             for f in self.fin.values()]}

    # ------------------------------------------------------------ run
    async def tick_loop(self):
        while True:
            try:
                self.tick()
            except Exception:
                import traceback
                traceback.print_exc()
            await asyncio.sleep(0.05)

    async def run(self):
        while True:
            try:
                await self.chain.sync()
                break
            except Exception:
                await asyncio.sleep(0.5)
        k, keys = self.oracle_set()
        if self.position >= len(keys) or keys[self.position] != self.pk:
            print("the key at position %d of the oracle list is not this fetcher's key" % self.position,
                  file=sys.stderr)
            sys.exit(2)
        self.store.load()
        self.store.sweep()
        host, port = self.conf["listen"].rsplit(":", 1)
        await Server(self.handle).start(host, int(port))
        print("fetcher c at position %d listening on %s" % (self.position, self.conf["listen"]), flush=True)
        await asyncio.gather(self.chain_loop(), self.files_loop(), self.tick_loop(), self.store.worker(),
                             self.store.flusher())


def main(conf_path):
    conf = json.load(open(conf_path))
    f = Fetcher(conf)
    asyncio.run(f.run())
