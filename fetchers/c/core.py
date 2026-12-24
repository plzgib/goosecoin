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
from ..eventlog import EventLog, say
from . import snapbuild
from .chainview import ChainView
from .net import Server, http
from .recs import get_rec
from .store import Store, sender_key, to_stderr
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
        self.from_proposer = set()         # signer: hashes of the records the proposer sent
        self.latest = None                 # signer: the proposal that came last, the only one it answers
        self.answered = (None, set(), set())      # signer: a core, the ids and records answered for it
        self.awaited = None                # signer: (ids, tip id) of the last answer until its proposal is back
        self.dead = False


class Proposal:
    def __init__(self, body, arrived):
        self.E, self.t = int(body["export_time"]), int(body["t"])
        self.core = bytes.fromhex(body["core"])
        self.sig = bytes.fromhex(body["sig"])
        self.b_hash = bytes.fromhex(body["b_hash"])
        self.recs, self.bad = [], False
        for r in body.get("records", []):
            try:
                self.recs.append(get_rec(r["type"], bytes.fromhex(r["hex"])))
            except Exception:
                self.bad = True
        self.back_for = body.get("user_ids")      # the ids of the answer that this one comes back for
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


class Finished:
    def __init__(self, snap, core, mine):
        self.snap, self.core, self.E = snap, core, snap.export_time
        self.handed = None
        self.mine = mine


class Fetcher:
    def __init__(self, conf):
        self.conf = conf
        self.noted = None                  # what was last said about the oracle list
        self.seat = wire.Seat((), None, {})        # the list in force, the own position in it, the peers' addresses
        self.knobs = dict(DEFAULT_KNOBS)
        self.knobs.update(conf.get("knobs", {}))
        self.clock = Clock(conf["clock"])
        ov = dict(conf.get("params_overrides", {}))
        self.params = get_params(conf.get("net", "goosecoin-3-test"), genesis_time=conf["genesis_time"], **ov)
        self.pk, self.sk = crypto.wallet_keys(bytes.fromhex(conf["secret_hex"]))
        os.makedirs(conf["data_dir"], exist_ok=True)
        self.events = EventLog(os.path.join(conf["data_dir"], "events.jsonl"))
        self.chain = ChainView(self.params, conf["node"], conf.get("view", ""), self.knobs["base_step"])
        self.store = Store(self)
        self.files = {}                    # export_time -> ExportFile
        self.newest = None
        self.pturn = None
        self.scopies = {}                  # proposer position -> Copy
        self.pending = []
        self.sigs = {}                     # core -> {oracle key: sig}
        self.signed = set()
        self.fin = {}                      # core -> Finished
        self.abuse_done = set()
        self.tasks = set()
        self.again = wire.Resend()         # messages a peer had no place for
        self.last_tip = None
        self.started = False               # True once run() has a whole chain copy and has read the records
        self.follow_list()

    # ------------------------------------------------------------ helpers
    position = property(lambda self: self.seat.pos)
    peers = property(lambda self: self.seat.peers)

    def now(self):
        return self.clock.now()

    def ev(self, name, **kw):
        d = {"ev": name, "vt": self.now()}
        d.update(kw)
        line = json.dumps(d) + "\n"
        try:
            self.events.write(line)
        except OSError:
            pass                            # a full disk costs log lines, it must not end the task that logs

    def spawn(self, coro):
        t = asyncio.get_event_loop().create_task(coro)
        self.tasks.add(t)
        t.add_done_callback(self.tasks.discard)

    async def _post(self, url, obj, headers=None):
        if headers is None:
            headers = {"X-Goose-From": str(self.position)}      # the node: nothing to sign
        try:
            # as long as a peer waits for a body: a large proposal on a slow line is not sent a second time
            await http("POST", url, json.dumps(obj).encode(), headers, timeout=wire.BODY_DEADLINE, limit=65536)
        except Exception:
            pass                            # one-way: never wait for or care about a peer

    def send_to(self, pos, path, obj):
        """One message to oracle pos, signed for the wire (PROTOCOL.md 3a)."""
        if pos in self.peers:
            self.spawn(self._deliver(self.again.add(wire.PeerMessage(self, pos, path, obj))))

    async def _deliver(self, m):
        """Like _post, but a message that did not get in is sent again a few times (tick_loop)."""
        try:
            if not m.ready():
                return
            st, _, _ = await http("POST", m.url, m.body, m.headers, timeout=wire.BODY_DEADLINE, limit=65536)
            if st in wire.REFUSED:
                self.again.refused(m)
        except Exception as e:
            if wire.refused(e):
                self.again.refused(m)

    def head_peer(self, path, header):
        """The key of the peer that signed the head of a request, or None (wire.Door)."""
        return self.seat.signer(self.params, path, header)

    def send_all(self, path, obj):
        for pos in self.peers:
            self.send_to(pos, path, obj)

    def oracle_set(self):
        return self.chain.state().sci.oracles_at(self.chain.tip + 1)

    def follow_list(self):
        """The own position and the peers', from the oracle list in force on the chain (PROTOCOL.md 3b)."""
        ch, was = self.chain, self.seat.keys
        self.seat, line = wire.place(ch.seats, ch.state().sci, ch.tip + 1, self.pk, self.conf)
        if ch.synced and line != self.noted:
            self.noted = line
            self.ev("note", msg=line)
            say("fetcher c: " + line, sys.stderr)
        if was in ((), self.seat.keys):
            return
        # a position may now name another oracle: the copies, proposals and own turn under way end. Signatures
        # are kept by key and still count; a finished snapshot names positions, so one that no longer passes
        # is dropped. Whatever has its signatures under this list is put together from them, also what was dropped
        # before when the chain went back over a change.
        for pos, c in self.scopies.items():
            c.dead = True
            self.ev("copy_dropped", export_time=c.E, t=c.t, proposer=pos, why="new oracle list")
        self.scopies, self.pending, self.pturn = {}, [], None
        self.signed.clear()
        old = [c for c, f in self.fin.items() if f.E > ch.last_export() and not self.passes(f.snap)]
        for core in old:
            del self.fin[core]
        k, keys = self.oracle_set()
        for core in [c for c, by in self.sigs.items() if sum(pk in keys for pk in by) >= k]:
            if snapbuild.parse_core(core)[0] > ch.last_export():
                self.try_finish(core)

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
        self.store.on_tip()                     # also takes the requests that waited for a file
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
                to_stderr()
            await asyncio.sleep(0.25)

    def on_tip(self):
        self.follow_list()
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
            check_snapshot(self.params, self.chain.state(), snap, self.chain.tip + 1, self.snap_time())
            return True
        except BlockError:
            return False

    def finished_passing(self, E):
        return any(f.E == E and self.passes(f.snap) for f in self.fin.values())

    def add_sig(self, core, pk, sig):
        wire.keep_sig(self.sigs, core, pk, sig)
        self.try_finish(core)

    def try_finish(self, core):
        if core in self.fin:
            return
        k, keys = self.oracle_set()
        d = {keys.index(pk): s for pk, s in self.sigs.get(core, {}).items() if pk in keys}
        if len(d) < k:
            return
        E, base, fh, confirms, entries = snapbuild.parse_core(core)
        poss = sorted(d)
        snap = Snapshot(E, base, confirms, entries, sum(1 << p for p in poss), [d[p] for p in poss], fh)
        assert snap.core == core
        f = Finished(snap, core, True)
        self.fin[core] = f
        wire.keep_newest(self.fin, wire.KEPT_FINISHED)
        self.ev("finished", export_time=E, core_sha3=self.sha3(core), signers=snap.signers,
                confirms=len(confirms), entries=len(entries))
        self.hand_in(f)
        self.send_all("/oracle/snapshot", {"hex": snap.encode().hex()})

    def hand_in(self, f):
        f.handed = self.chain.tip
        self.spawn(self._post(self.conf["node"].rstrip("/") + "/snapshot", {"hex": f.snap.encode().hex()}))
        self.ev("handed_in", export_time=f.E, core_sha3=self.sha3(f.core))

    def rehand(self):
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
            return
        if snap.core not in self.fin:
            f = Finished(snap, snap.core, False)
            f.handed = self.chain.tip
            self.fin[snap.core] = f
            wire.keep_newest(self.fin, wire.KEPT_FINISHED)

    def on_signature(self, body):
        core, pos, sig = bytes.fromhex(body["core"]), int(body["position"]), bytes.fromhex(body["sig"])
        if snapbuild.parse_core(core)[0] <= self.chain.last_export():
            return
        _, keys = self.oracle_set()
        if 0 <= pos < len(keys) and crypto.verify(keys[pos], self.params.CHAIN_ID + core, self.params.CTX_SNAP, sig):
            self.add_sig(core, keys[pos], sig)

    # ------------------------------------------------------------ turns (08 section 9, Propose)
    def tick(self):
        self.follow_list()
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

    def proposer_work(self, back_to=None, ids=(), had=()):
        """Builds and proposes. A proposal has no records in it, but the one that goes back to an oracle after its
        answer has the records for the ids named there (PART_USERS of them at most) that it did not send itself."""
        pt = self.pturn
        ef = self.newest
        if pt is None or ef is None or pt.E != ef.export_time:
            return
        if self.finished_passing(pt.E):
            return
        ch = self.chain
        if pt.base is not None:
            if ch.id_at(pt.base) != pt.base_id or ch.flagged_above(pt.base) or pt.base not in ch.states:
                pt.base = None
        if pt.base is None:
            b = ch.choose_base(self.knobs["base_step"], self.knobs["base_depth"])
            if b is None or b not in ch.states:
                return
            pt.base, pt.base_id = b, ch.id_at(b)
        recs = self.turn_recs(pt.copy)
        b = self.build_for(ef, pt.base, recs)
        core = b.core
        if back_to is None:
            if core == pt.last_core:
                return
            targets = list(self.peers)
        else:
            targets = [back_to]
        ids = sorted(ids)[:wire.PART_USERS]
        out = [r for u in ids for r in b.picked.get(u, ()) if r.h not in had]
        sig = crypto.sign(self.sk, self.params.CHAIN_ID + core, self.params.CTX_SNAP)
        pt.last_core = core
        pt.proposed.add(core)
        self.add_sig(core, self.pk, sig)
        msg = {"export_time": pt.E, "t": pt.t, "core": core.hex(), "sig": sig.hex(), "b_hash": pt.base_id.hex(),
               "records": [r.wire() for r in out]}
        if back_to is not None:
            msg["user_ids"] = ids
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
        had = set()
        for r in body.get("records", []):
            try:
                rec = get_rec(r["type"], bytes.fromhex(r["hex"]))
            except Exception:
                continue
            had.add(rec.h)
            pt.copy.extra[rec.h] = rec
            self.store.submit(rec.type, rec.raw, "oracle:%d" % frm, source="oracle")
        self.proposer_work(back_to=frm, ids=set(int(x) for x in body.get("user_ids", [])), had=had)

    # ------------------------------------------------------------ check and sign
    def on_proposal(self, body, frm):
        pr = Proposal(body, self.now())
        # a proposal counts only from the oracle whose turn it names: no other oracle can send an old one again
        _, keys = self.oracle_set()
        pos = (pr.E // self.knobs["export_period"] + pr.t) % len(keys) if pr.t >= 0 else -1
        pr.proposer = pos
        if self.position is None or frm != pos \
                or not crypto.verify(keys[pos], self.params.CHAIN_ID + pr.core, self.params.CTX_SNAP, pr.sig):
            return self._check_ev(pr, "drop", 1)
        # a part comes with the same core: it takes the place of the one before, whose records are in the copy
        self.pending = [p for p in self.pending if not p.done and not (
            p.item1 and (p.proposer, p.E, p.t, p.core) == (pos, pr.E, pr.t, pr.core))] + [pr]
        # each proposer has its own few places, so one proposer's messages never push out another's
        mine = [p for p in self.pending if p.proposer == pos]
        if len(mine) > self.PENDING_PER_PROPOSER:
            self.pending.remove(mine[0])
        self.check_proposal(pr)

    PENDING_PER_PROPOSER = 16

    def process_pending(self):
        self.follow_list()                 # the copy of the chain may have moved while a file came in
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
            if pos == self.position or not crypto.verify(keys[pos], self.params.CHAIN_ID + pr.core,
                                                         self.params.CTX_SNAP, pr.sig):
                return self._check_ev(pr, "drop", 1)
            pr.proposer, pr.item1 = pos, True
            c = self.scopes_get(pos, pr.E, pr.t, now)
            pr.copy = c
            c.latest = pr
            if c.awaited is not None and pr.back_for == c.awaited[0]:
                c.awaited = None
            for rec in pr.recs:
                c.extra[rec.h] = rec
                c.from_proposer.add(rec.h)
                self.store.submit(rec.type, rec.raw, "oracle:%d" % pos, source="oracle")
            self.add_sig(pr.core, keys[pos], pr.sig)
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
                self.add_sig(pr.core, self.pk, sig)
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
        # An answer names PART_USERS ids at most, and each id once for this core, unless a record has come up that
        # no answer carried. The next answer waits for the proposal that the last one brings back. When the tip
        # moves before that, a message may have been lost, and the ids of the last answer are named again.
        tip_id = ch.hc.tip_id
        if c.latest is not pr or (c.awaited is not None and c.awaited[1] == tip_id):
            return self._check_ev(pr, "wait", 5)
        if c.answered[0] != pr.core:
            c.answered = (pr.core, set(), set())
        _, named, carried = c.answered
        if c.awaited is not None:
            named -= set(c.awaited[0])
            c.awaited = None
        part, rs = [], []
        for u in sorted(ids):
            own = [r for r in mine.picked.get(u, ()) if r.h not in c.from_proposer]
            if u not in named or any(r.h not in carried for r in own):
                part.append(u)
                rs.extend(own)
            if len(part) == wire.PART_USERS:
                break
        if not part:
            return self._check_ev(pr, "wait", 5)
        named.update(part)
        carried.update(r.h for r in rs)
        c.awaited = (part, tip_id)
        self.send_to(pr.proposer, "/oracle/answer", {"export_time": pr.E, "t": pr.t, "core": pr.core.hex(),
                                                     "user_ids": part, "records": [r.wire() for r in rs]})
        return self._check_ev(pr, "answer", 5, part)

    def scopes_get(self, pos, E, t, now):
        """The signer's copy for this proposer: taken when a proposal passed item 1 and there is none for this
        export_time and t; a copy it had for that proposer is dropped at that moment."""
        c = self.scopies.get(pos)
        if c is not None and (c.E, c.t) == (E, t):
            return c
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
        if not self.started:
            return 503, {"error": "starting: the chain copy has not caught up yet"}
        if method != "POST":
            return 404, {"error": "no route"}
        if path == "/submit":
            try:
                obj = json.loads(body or b"{}")
            except Exception:
                return 400, {"error": "bad json"}
            try:
                kind, raw = obj["type"], bytes.fromhex(obj["hex"])
            except Exception:
                return 400, {"error": "bad body"}
            sender = sender_key(wire.client_address(self.conf, lambda n: headers.get(n.lower()), peer))
            fut = self.store.submit(kind, raw, sender)
            try:
                return 200, await asyncio.wait_for(asyncio.shield(fut), 5)
            except asyncio.TimeoutError:
                return 200, {"result": "queued", "reason": "waiting for the signature check"}
        if path.startswith("/oracle/"):
            # PROTOCOL.md 3a: the sender is the oracle whose key signed the message, never a bare header
            seat = self.seat
            try:
                frm, obj = wire.open_message(self.params, seat.keys, seat.pos, path, body,
                                             lambda n: headers.get(n.lower()))
            except Exception:
                return 400, {"error": "bad json"}
            if frm not in seat.peers:
                return 403, {"error": "not signed by an oracle of the list"}
            fn = {"/oracle/proposal": lambda frm: self.on_proposal(obj, frm),
                  "/oracle/answer": lambda frm: self.on_answer(obj, frm),
                  "/oracle/signature": lambda frm: self.on_signature(obj),
                  "/oracle/snapshot": lambda frm: self.on_snapshot(obj),
                  "/oracle/records": lambda frm: self.on_records(obj, frm)}.get(path)
            if fn is None:
                return 404, {"error": "no route"}
            asyncio.get_event_loop().call_soon(self._take, fn, seat.keys[frm])
            return 200, {"queued": True}
        return 404, {"error": "no route"}

    def _take(self, fn, pk):
        """A message from the peer with key pk. The list may have changed since its signature was checked."""
        try:
            self.follow_list()
            frm = self.seat.peer(pk)
            if frm is not None:
                fn(frm)
        except Exception:
            to_stderr()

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
                for m in self.again.due():
                    self.spawn(self._deliver(m))
                self.tick()
            except Exception:
                to_stderr()
            await asyncio.sleep(0.05)

    async def run(self):
        # the port opens first: a long first sync must not look like a dead fetcher (handle() answers only /status)
        host, port = self.conf["listen"].rsplit(":", 1)
        await Server(self.handle, wire.Door(self.conf, self.head_peer), lambda: self.peers).start(host, int(port))
        say("fetcher c listening on %s" % self.conf["listen"], sys.stdout)
        # one sync() makes at most 100 rounds: part way, the state can still show an older oracle set
        said = None
        while not self.chain.synced:
            before, why = self.chain.hc.tip_id, "no blocks from the node above height %d" % self.chain.tip
            try:
                await self.chain.sync()
            except Exception as e:
                why = repr(e)
            if not self.chain.synced:
                if self.chain.hc.tip_id != before:
                    say("fetcher c: first sync, the chain copy is at height %d" % self.chain.tip, sys.stdout)
                elif why != said:                    # nothing gained: say why, once
                    said = why
                    self.ev("error", where="chain", what=why)
                await asyncio.sleep(0.5)
        self.follow_list()                   # a key that is not in the list (yet) is no reason to stop
        self.store.load()
        self.store.sweep()
        self.started = True
        await asyncio.gather(self.chain_loop(), self.files_loop(), self.tick_loop(), self.store.worker(),
                             self.store.flusher())


def main(conf_path):
    conf = json.load(open(conf_path))
    f = Fetcher(conf)
    asyncio.run(f.run())
