"""The fetcher B oracle: 08 §9 and §10 on the test network of fetchers/PROTOCOL.md."""
import collections
import hashlib
import json
import os
import sys
import threading
import time

from goose3 import codec, crypto, get_params, science
from goose3.codec import _Reader, _frame_snapshot

from .. import wire
from ..eventlog import EventLog, say
from . import build, files
from .chainview import ChainView
from . import net
from .net import Clock, Sender, request
from .store import Store

KNOB_DEFAULTS = {
    "ready_delay": 1200, "turn_length": 300, "copy_life": 300, "export_period": 14400, "fetch_every": 120,
    "future_limit": 600, "base_step": 120, "base_depth": 12, "request_life_blocks": 40320, "made_ahead": 12,
    "per_sender_queue": 4, "fixed_set": True,
}


class FileInfo:
    def __init__(self, export_time, fhash, lm, users, ready_delay, accepted):
        self.export_time, self.file_hash, self.lm, self.users = export_time, fhash, lm, users
        self.ready_at = lm + ready_delay
        self.accepted = accepted


class Copy:
    """A signer's copy for one proposer: one export, one turn number."""

    def __init__(self, proposer, key, taken, rs):
        self.proposer, self.key, self.taken = proposer, key, taken
        self.rs = rs                         # the fixed set, plus what the proposer sends in this turn
        self.sent = set()                    # hashes of records the proposer sent in this turn
        self.asked_core = None               # the core that `asked` belongs to
        self.asked = set()                   # user IDs that answers named, hashes of records they carried
        self.open = None                     # the last answer until its proposal is back: (user IDs, tip then)
        self.props = {}                      # core -> Prop
        self.newest = None                   # the Prop that came last: only this one is answered


class Prop:
    def __init__(self, msg, core, frm):
        self.msg, self.core, self.frm = msg, core, frm
        self.sig = bytes.fromhex(msg["sig"])
        self.bhash = bytes.fromhex(msg["b_hash"])
        self.recs = []
        self.added = False
        self.done = False
        self.memo = None
        self.last = None
        self.owner = None
        self.h = build.sha3(core + self.sig)
        self.seen_vt = None


class Fin:
    def __init__(self, snap, core):
        self.snap, self.core = snap, core
        self.export_time = snap.export_time
        self.sent_tip = None
        self.peers_sent = False


class Oracle:
    def __init__(self, conf):
        self.conf = conf
        self.knobs = dict(KNOB_DEFAULTS)
        self.knobs.update(conf.get("knobs", {}))
        self.params = get_params(conf.get("net", "goosecoin-3-test"), genesis_time=conf["genesis_time"],
                                 **dict(conf.get("params_overrides", {})))
        self.clock = Clock.from_conf(conf["clock"])
        self.pk, self.sk = crypto.wallet_keys(bytes.fromhex(conf["secret_hex"]))
        self.lk = threading.RLock()
        self.view = conf.get("view", "")
        self.node = conf["node"].rstrip("/")
        self.kessler = conf["kessler"].rstrip("/")
        self.noted = None                    # what was last said about the oracle list
        self.seat = wire.Seat((), None, {})  # the list in force, the own position in it and the peers' addresses
        self.data_dir = conf["data_dir"]
        os.makedirs(self.data_dir, exist_ok=True)
        self._ev = EventLog(os.path.join(self.data_dir, "events.jsonl"))
        self._evlk = threading.Lock()
        self.chain = ChainView(self.params, self.node, self.view, base_step=self.knobs["base_step"])
        self.sender = Sender(conf["position"])
        self.files = {}
        self.newest = 0
        self.store = Store(self, os.path.join(self.data_dir, "records.json"))
        self.inbox = collections.deque()
        self.copies = {}
        self.pt = None
        self.sigs = {}                       # core -> {oracle key: sig}
        self.finished = {}
        self.ready_logged = set()
        self.abuse_logged = set()
        self.seen = None
        self.live_count = 0
        self.pending = {}
        self.stop = False
        self.follow_list()

    # ------------------------------------------------------------ small things
    pos = property(lambda self: self.seat.pos)
    peers = property(lambda self: self.seat.peers)

    def log(self, ev, **kw):
        d = {"ev": ev, "vt": self.clock.now()}
        d.update(kw)
        line = json.dumps(d) + "\n"
        with self._evlk:
            try:
                self._ev.write(line)
            except OSError:
                pass                          # a full disk costs log lines, it must not end the loop that logs

    @property
    def tip(self):
        return self.chain.tip

    def newest_users(self):
        f = self.files.get(self.newest)
        return f.users if f is not None else None

    def tip_time(self):
        return self.chain.tip_time()

    def my_position(self):
        _, keys = self.chain.oracles()
        for i, k in enumerate(keys):
            if k == self.pk:
                return i
        return None

    def follow_list(self):
        """The own position and the peers', from the oracle list in force on the chain (PROTOCOL.md 3b)."""
        ch, was = self.chain, self.seat.keys
        self.seat, line = wire.place(ch.seats, ch.tip_state().sci, ch.tip + 1, self.pk, self.conf)
        if ch.synced and line != self.noted:
            self.noted = line
            self.log("note", msg=line)
            say("fetcher b: " + line, sys.stderr)
        if was in ((), self.seat.keys):
            return
        # a position may now name another oracle: the copies, proposals and own turn under way end. Signatures
        # are kept by key and still count; a finished snapshot names positions, so one that no longer passes
        # is dropped. Whatever has its signatures under this list is put together from them, also what was dropped
        # before when the chain went back over a change.
        for cp in list(self.copies.values()):
            self._drop_copy(cp, "new oracle list")
        self.pending.clear()
        self.pt = None
        last = ch.tip_state().sci.last_export
        old = [c for c, f in self.finished.items() if f.export_time > last and not self._passes(f.snap)]
        for core in old:
            del self.finished[core]
        k, keys = ch.oracles()
        for core in [c for c, by in self.sigs.items() if sum(pk in keys for pk in by) >= k]:
            if build.parse_core(core)[3] > last:
                self._try_finish(core)

    def passon(self, rec):
        """08 §10.3: a record taken or set aside goes once to the other oracles."""
        msg = {"records": [{"type": rec.kind, "hex": rec.raw.hex()}]}
        for j in self.peers:
            self.send_peer(j, "/oracle/records", msg)

    def send_peer(self, j, path, obj):
        """One message to oracle j, signed for the wire (PROTOCOL.md 3a)."""
        if j in self.peers:
            self.sender.post_peer(wire.PeerMessage(self, j, path, obj))

    def head_peer(self, path, header):
        """The key of the peer that signed the head of a request, or None (wire.Door)."""
        return self.seat.signer(self.params, path, header)

    def send_all(self, path, obj):
        for j in self.peers:
            self.send_peer(j, path, obj)

    def verify(self, rec):
        return self.store.verify(rec)

    # ------------------------------------------------------------ fetch (08 §9 Fetch)
    def fetch_once(self):
        now = self.clock.now()
        r = request("GET", self.kessler + "/stats/tables.xml", limit=wire.MAX_TABLES_FILE,
                    deadline=wire.TABLES_DEADLINE)
        if r is None or r[0] != 200:
            return
        ut = files.read_update_time(r[2])
        lm_t = files.http_time(r[1].get("last-modified"))
        if ut is None or lm_t is None:
            return
        with self.lk:
            if ut <= self.newest or ut in self.files:
                return
        if ut > now + self.knobs["future_limit"]:
            self.log("files_rejected", export_time=ut, why="update_time too far ahead")
            return
        r = request("GET", self.kessler + "/stats/user.gz", timeout=30, limit=wire.MAX_USER_GZ,
                    deadline=wire.USER_GZ_DEADLINE)
        if r is None or r[0] != 200:
            return
        lm_u = files.http_time(r[1].get("last-modified"))
        if lm_u is None or lm_u < lm_t:
            return                                       # still being written: try again later
        try:
            raw = wire.gunzip(r[2])
        except Exception:
            return
        try:
            users = files.read_users(raw)
        except Exception as e:
            self.log("files_rejected", export_time=ut, why="not usable: %s" % (e,))
            return
        fh = files.file_hash(raw)
        with self.lk:
            if ut <= self.newest:
                return
            fi = FileInfo(ut, fh, lm_u, users, self.knobs["ready_delay"], self.clock.now())
            self.files[ut] = fi
            self.newest = ut
            for e in sorted(self.files)[:-3]:
                del self.files[e]
            self.store.new_export()
            self.live_count += 1
            self.log("files", export_time=ut, file_hash=fh.hex(), users_in_file=len(users))

    def fetch_loop(self):
        while not self.stop:
            try:
                self.fetch_once()
            except Exception as e:
                self.log("error", where="fetch", what=repr(e))
            time.sleep(max(0.05, self.clock.real(self.knobs["fetch_every"])))

    def chain_loop(self):
        while not self.stop:
            try:
                self.chain.sync(self.lk)
                if self.chain.error:
                    self.log("error", where="chain", what=self.chain.error)
                    self.chain.error = None
            except Exception as e:
                self.log("error", where="chain", what=repr(e))
            time.sleep(0.15)

    _save_failed = False

    def save_records(self):
        """A save that fails (a full disk) must not stop the loop: the store tries again after a second, and only
        the first failure of a run is logged, and said on stderr: a log on the same full disk cannot say it."""
        try:
            self.store.save()
            if not self.store.dirty:                 # a save held back by the one-second limit is no success
                self._save_failed = False
        except OSError as e:
            if not self._save_failed:
                self._save_failed = True
                self.log("error", where="save", what=repr(e))
                try:
                    print("fetcher b: the held records could not be saved: %r" % e, file=sys.stderr, flush=True)
                except OSError:
                    pass

    def tick_loop(self):
        while not self.stop:
            try:
                self.sender.resend()
                self.tick()
                self.save_records()
            except Exception as e:
                import traceback
                self.log("error", where="tick", what=repr(e), tb=traceback.format_exc()[-800:])
            time.sleep(0.05)

    # ------------------------------------------------------------ messages in
    def post_in(self, kind, msg, pk):
        """pk: the key of the peer that sent it. The list may change before the message is read."""
        with self.lk:
            self.inbox.append((kind, msg, pk))

    def _drain(self):
        while self.inbox:
            kind, msg, pk = self.inbox.popleft()
            frm = self.seat.peer(pk)
            if frm is None:
                continue
            try:
                if kind == "proposal":
                    self._on_proposal(msg, frm)
                elif kind == "answer":
                    self._on_answer(msg, frm)
                elif kind == "signature":
                    self._on_signature(msg)
                elif kind == "snapshot":
                    self._on_snapshot(msg)
                elif kind == "records":
                    self._on_records(msg, frm)
            except Exception as e:
                self.log("error", where="inbox:" + kind, what=repr(e))

    def _valid_oracle(self, j):
        mp = self.my_position()
        _, keys = self.chain.oracles()
        return isinstance(j, int) and 0 <= j < len(keys) and j != mp

    def _on_records(self, msg, frm):
        if not self._valid_oracle(frm):
            return
        for r in msg.get("records", []):
            try:
                self.store.submit(r["type"], bytes.fromhex(r["hex"]), "oracle:%d" % frm, wait=0)
            except Exception:
                pass

    def _decode_recs(self, lst):
        out = []
        for r in lst:
            try:
                out.append(build.decode(r["type"], bytes.fromhex(r["hex"])))
            except Exception:
                out.append(None)
        return out

    # ------------------------------------------------------------ turns
    def _turn(self, now):
        """(E, F, t) of the newest export if its turns have started and not ended."""
        F = self.files.get(self.newest)
        if F is None:
            return None
        if self.chain.tip_state().sci.last_export >= F.export_time:
            return None
        if now < F.ready_at:
            return None
        return F.export_time, F, int((now - F.ready_at) // self.knobs["turn_length"])

    def tick(self):
        with self.lk:
            now = self.clock.now()
            self.follow_list()
            self._drain()
            key = (self.chain.version, self.newest, self.live_count)
            for cp in list(self.copies.values()):
                if now - cp.taken >= self.knobs["copy_life"]:
                    self._drop_copy(cp, "life")
            if key != self.seen:
                self.store.sweep()
            self._handin_finished()
            F = self.files.get(self.newest)
            if F is not None and now >= F.ready_at and F.export_time not in self.ready_logged:
                self.ready_logged.add(F.export_time)
                self.log("ready", export_time=F.export_time)
            if key != self.seen or any(not p.done for c in self.copies.values() for p in c.props.values()):
                self._work_all(now)
            tt = self._turn(now)
            mp = self.my_position()
            if tt is None or mp is None:
                self.pt = None
            else:
                E, F, t = tt
                _, keys = self.chain.oracles()
                owner = (E // self.knobs["export_period"] + t) % len(keys)
                if owner != mp:
                    self.pt = None
                else:
                    if self.pt is None or self.pt["key"] != (E, t):
                        rs = self.store.held_set()
                        self.pt = {"key": (E, t), "E": E, "t": t, "rs": rs, "base": None, "base_id": None,
                                   "last_core": None, "seen": None, "ans": {}}
                        self.log("copy", role="proposer", export_time=E, t=t, proposer=mp, records=rs.count())
                    if self.pt["seen"] != key:
                        self._propose(self.pt, F)
            self.seen = key

    # ------------------------------------------------------------ the records of a turn
    def _recset(self, rs):
        if self.knobs["fixed_set"]:
            return rs
        return rs.merged(self.store.held_set())

    # ------------------------------------------------------------ propose
    def _finished_passing(self, E):
        for f in self.finished.values():
            if f.export_time == E and self._passes(f.snap):
                return True
        return False

    def _passes(self, snap):
        try:
            t = max(int(self.clock.now()), self.tip_time() + 1)
            science.check_snapshot(self.params, self.chain.tip_state(), snap, self.tip + 1, t)
            return True
        except Exception:
            return False

    def _base_for(self, pt):
        ch = self.chain
        b = pt["base"]
        if b is not None and ch.id_at(b) == pt["base_id"] and ch.state_at(b) is not None \
                and (ch.last_mark() is None or ch.last_mark() <= b) \
                and ch.tip - b < self.params.SNAP_AGE_BLOCKS:
            return b
        b = ch.choose_base(self.knobs["base_step"], self.knobs["base_depth"])
        if ch.state_at(b) is None:
            b = None
        pt["base"] = b
        pt["base_id"] = ch.id_at(b) if b is not None else None
        return b

    def _build(self, E, F, b, rs):
        S = self.chain.state_at(b)
        return build.build_core(self.params, S, b, F.users, E, F.file_hash, self._recset(rs), self.tip,
                                self.verify, self.knobs["request_life_blocks"]), S

    def _propose(self, pt, F, answer_from=None, uids=(), had=()):
        """A proposal carries no records. The one that goes back after an answer brings those of the user IDs the
        answer named (at most PART_USERS), without the ones the answer itself carried."""
        E = pt["E"]
        pt["seen"] = (self.chain.version, self.newest, self.live_count)
        if self._finished_passing(E) and answer_from is None:
            return
        b = self._base_for(pt)
        if b is None:
            return
        built, S = self._build(E, F, b, pt["rs"])
        core = built.core
        sig = crypto.sign(self.sk, self.params.CHAIN_ID + core, self.params.CTX_SNAP)
        self._abuse(E, built, S, b)
        self._add_sig(core, self.pk, sig)
        recs, back = [], {}
        if answer_from is None:
            if core == pt["last_core"]:
                return
            to = sorted(self.peers)
        else:
            to = [answer_from]
            back = {"user_ids": sorted(uids)[:wire.PART_USERS]}
            for u in back["user_ids"]:
                recs += [r for r in built.chosen_for(u) if r.h not in had]
        pt["last_core"] = core
        pt.setdefault("proposed", set()).add(core)
        msg = {"export_time": E, "t": pt["t"], "core": core.hex(), "sig": sig.hex(),
               "b_hash": self.chain.id_at(b).hex(),
               "records": [{"type": r.kind, "hex": r.raw.hex()} for r in recs], **back}
        for j in to:
            self.send_peer(j, "/oracle/proposal", msg)
        self.log("propose", export_time=E, t=pt["t"], base_height=b, core_sha3=build.sha3(core).hex(),
                 confirms=len(built.confirms), entries=len(built.entries), to=to)

    def _on_answer(self, msg, frm):
        pt = self.pt
        if pt is None or not self._valid_oracle(frm):
            return
        if msg.get("export_time") != pt["E"] or msg.get("t") != pt["t"]:
            return
        try:
            core = bytes.fromhex(msg["core"])
        except Exception:
            return
        if core not in pt.get("proposed", ()):
            return                                       # an answer counts only for a core this turn proposed
        had = set()
        for r in self._decode_recs(msg.get("records", [])):
            if r is not None:
                had.add(r.h)
                pt["rs"].add(r)
                self.store.submit(r.kind, r.raw, "oracle:%d" % frm, wait=0)
        F = self.files.get(pt["E"])
        if F is None:
            return
        self._propose(pt, F, answer_from=frm, uids=set(msg.get("user_ids", [])), had=had)

    def _abuse(self, E, built, S, b):
        if E in self.abuse_logged:
            return
        self.abuse_logged.add(E)
        self.log("abuse", export_time=E, first_links=built.first_links,
                 first_links_low_credit=built.first_links_low, moves_waiting=built.moves_waiting,
                 top_senders=self.store.top_senders())

    # ------------------------------------------------------------ signer: check and sign
    def _drop_copy(self, cp, why):
        if self.copies.get(cp.proposer) is cp:
            del self.copies[cp.proposer]
        self.log("copy_dropped", export_time=cp.key[0], t=cp.key[1], proposer=cp.proposer, why=why)

    def _on_proposal(self, msg, frm):
        core = bytes.fromhex(msg["core"])
        pc = build.parse_core(core)
        if pc is None:
            return
        p = Prop(msg, core, frm)
        p.seen_vt = self.clock.now()
        # item 1 before anything is kept: the proposal is signed by the key whose turn its (E, t) names
        t = msg.get("t") if isinstance(msg.get("t"), int) else None      # it is logged below
        _, keys = self.chain.oracles()
        owner = None
        if isinstance(t, int) and t >= 0 and keys and msg.get("export_time") == pc[3]:
            owner = (pc[3] // self.knobs["export_period"] + t) % len(keys)
        # and it comes from that oracle: no other oracle can send an old one again
        if owner is None or self.my_position() in (None, owner) or frm != owner \
                or not crypto.verify(keys[owner], self.params.CHAIN_ID + core, self.params.CTX_SNAP, p.sig):
            self.log("check", export_time=pc[3], t=t, proposer=owner, core_sha3=build.sha3(core).hex(),
                     result="drop", item=1)
            return
        p.owner = owner
        for c in self.copies.values():
            p0 = c.props.get(p.h)
            if p0 is not None and c.key == (pc[3], msg.get("t")):
                # the same bytes again: its records may be new
                p0.msg = msg
                p0.added = False
                p0.done = False
                if p0.memo is None or p0.memo[0] != "signed":
                    p0.last = None                       # check again even if it brings no new record
                c.newest = p0
                return
        if p.h in self.pending:
            return
        self.pending[p.h] = p
        # each proposer has its own few places, so one proposer's messages never push out another's
        mine = [h for h, q in self.pending.items() if q.owner == owner]
        for h in mine[:-self.PENDING_PER_PROPOSER]:
            del self.pending[h]

    PENDING_PER_PROPOSER = 16

    def _work_all(self, now):
        for h, p in list(self.pending.items()):
            if self._work_new(h, p, now):
                del self.pending[h]
        for cp in list(self.copies.values()):
            for core, p in list(cp.props.items()):
                if not p.done:
                    self._work(cp, p, now)

    def _work_new(self, h, p, now):
        """Item 1 and the copy. Returns True when the proposal has left the waiting list."""
        pc = build.parse_core(p.core)
        E = pc[3]
        if p.msg.get("export_time") != E:
            return True
        if now - p.seen_vt > 2 * self.knobs["export_period"]:
            return True
        if E < self.newest:
            return True                                            # item 2 can never pass
        F = self.files.get(E)
        if F is None or now < F.ready_at:
            return False                                           # not ready for that export yet
        t = p.msg.get("t")
        _, keys = self.chain.oracles()
        n = len(keys)
        if not isinstance(t, int) or t < 0 or n == 0:
            return True
        owner = (E // self.knobs["export_period"] + t) % n
        mp = self.my_position()
        # item 1
        if owner == mp or not crypto.verify(keys[owner], self.params.CHAIN_ID + p.core, self.params.CTX_SNAP, p.sig):
            self.log("check", export_time=E, t=t, proposer=owner, core_sha3=build.sha3(p.core).hex(),
                     result="drop", item=1)
            return True
        p.owner = owner
        key = (E, t)
        cp = self.copies.get(owner)
        if cp is None or cp.key != key:
            if cp is not None:
                self._drop_copy(cp, "replaced")
            rs = self.store.held_set()
            cp = Copy(owner, key, now, rs)
            self.copies[owner] = cp
            self.log("copy", role="signer", export_time=E, t=t, proposer=owner, records=rs.count())
        cp.props[p.h] = p
        wire.keep_newest(cp.props, self.PENDING_PER_PROPOSER)
        cp.newest = p
        self._work(cp, p, now)
        return True

    def _check_log(self, p, E, t, result, item=None, user_ids=None):
        memo = (result, item, tuple(user_ids) if user_ids is not None else None)
        if p.memo == memo:
            return
        p.memo = memo
        d = dict(export_time=E, t=t, proposer=p.owner, core_sha3=build.sha3(p.core).hex(), result=result)
        if item is not None:
            d["item"] = item
        if user_ids is not None:
            d["user_ids"] = list(user_ids)
        self.log("check", **d)

    def _work(self, cp, p, now):
        pc = build.parse_core(p.core)
        E, b = pc[3], pc[4]
        t = cp.key[1]
        ch = self.chain
        # records of this proposal join the copy (everything the proposer has sent in this turn)
        if not p.added:
            p.added = True
            p.recs = self._decode_recs(p.msg.get("records", []))
            if cp.open is not None and p.msg.get("user_ids") == cp.open[0]:
                cp.open = None
            for r in p.recs:
                if r is not None:
                    cp.rs.add(r)
                    cp.sent.add(r.h)
                    self.store.submit(r.kind, r.raw, "oracle:%d" % cp.proposer, wait=0)
        sig_state = (ch.version, self.newest, cp.rs.count(), self.live_count if not self.knobs["fixed_set"] else 0)
        if p.last == sig_state:
            return
        p.last = sig_state
        # item 2
        F = self.files.get(E)
        if F is None or F.file_hash != pc[5] or E != self.newest:
            self._check_log(p, E, t, "drop", 2)
            p.done = True
            return
        # item 3
        P = self.params
        if b % self.knobs["base_step"] != 0 or b < P.GENESIS_HEIGHT:
            self._check_log(p, E, t, "drop", 3)
            p.done = True
            return
        idb = ch.id_at(b)
        if idb is None or idb != p.bhash or not (self.knobs["base_depth"] <= ch.tip - b < P.SNAP_AGE_BLOCKS) \
                or (ch.last_mark() is not None and ch.last_mark() > b) or ch.state_at(b) is None:
            self._check_log(p, E, t, "wait", 3)
            return
        # item 4
        bad = False
        for r in p.recs:
            if r is None:
                bad = True
                break
            if self.store.sigcheck(r) is not None:
                bad = True
                break
        if bad:
            self._check_log(p, E, t, "drop", 4)
            p.done = True
            return
        if any(r.obj.made > ch.tip for r in p.recs):
            self._check_log(p, E, t, "wait", 4)
            return
        # item 5. 08 §9 Check and sign (g, 2026-11-30, closes Q3b-2): a keep record this oracle holds
        # now for a user whose waiting move the proposal completes joins the records of the turn, also
        # when it came after the copy was taken. The build then differs and the answer carries it.
        Sb = ch.state_at(b)
        for (u, a, how) in pc[6]:
            U = Sb.sci.users.get(u) if how == 0 else None
            if U is None or U.move_to != a:
                continue
            kr = self.store.keep.get(u)
            if (kr is not None and kr.h not in cp.rs.keeps.get(u, {}) and kr.obj.made <= ch.tip
                    and kr.obj.made >= U.move_at - P.REBIND_BLOCKS and kr.obj.addr == U.addr):
                cp.rs.add(kr)
                self.log("keep_added", export_time=E, t=t, proposer=cp.proposer, user_id=u)
        # item 5
        built, S = self._build(E, F, b, cp.rs)
        self._abuse(E, built, S, b)
        if built.core == p.core:
            sig = crypto.sign(self.sk, P.CHAIN_ID + p.core, P.CTX_SNAP)
            p.done = True
            self._check_log(p, E, t, "signed")
            self.log("signed", export_time=E, t=t, proposer=cp.proposer, core_sha3=build.sha3(p.core).hex())
            # 08 §9 Finished: "A signer has the proposer's signature from the proposal" (fix by the lead:
            # without this a proposer that keeps the snapshot to itself held it back, N3b-2)
            self._add_sig(p.core, ch.oracles()[1][cp.proposer], p.sig)
            self._add_sig(p.core, self.pk, sig)
            self.send_all("/oracle/signature", {"core": p.core.hex(), "position": self.my_position(),
                                                "sig": sig.hex()})
            return
        uids, recs = self._next_part(cp, p, built) if cp.newest is p else ([], [])
        if uids:
            self.send_peer(cp.proposer, "/oracle/answer",
                           {"export_time": E, "t": t, "core": p.core.hex(), "user_ids": uids,
                            "records": [{"type": r.kind, "hex": r.raw.hex()} for r in recs]})
            self._check_log(p, E, t, "answer", 5, uids)
        else:
            self._check_log(p, E, t, "wait", 5)

    def _next_part(self, cp, p, built):
        """What the next answer names and carries: the lowest PART_USERS of the user IDs for which the builds
        differ, leaving out those that an answer for the same core has named already, unless there is a record to
        send that none has carried. Nothing while the proposal for the last answer is still to come; but if the
        tip has moved since, that one counts as lost and its user IDs are named again."""
        tip_id = self.chain.tip_id()
        if cp.open is not None and cp.open[1] == tip_id:
            return [], []
        if cp.asked_core != p.core:
            cp.asked_core, cp.asked = p.core, set()
        if cp.open is not None:
            cp.asked -= set(cp.open[0])
            cp.open = None
        uids, recs = [], []
        for u in sorted(build.differing_uids(build.parse_core(p.core), build.parse_core(built.core))):
            own = [r for r in built.chosen_for(u) if r.h not in cp.sent]
            if u in cp.asked and all(r.h in cp.asked for r in own):
                continue
            uids.append(u)
            recs.extend(own)
            if len(uids) >= wire.PART_USERS:
                break
        cp.asked.update(uids)
        cp.asked.update(r.h for r in recs)
        if uids:
            cp.open = (uids, tip_id)
        return uids, recs

    # ------------------------------------------------------------ signatures and finishing
    def _on_signature(self, msg):
        core = bytes.fromhex(msg["core"])
        pos = msg["position"]
        sig = bytes.fromhex(msg["sig"])
        _, keys = self.chain.oracles()
        if not isinstance(pos, int) or not 0 <= pos < len(keys):
            return
        if build.parse_core(core) is None:
            return
        if not crypto.verify(keys[pos], self.params.CHAIN_ID + core, self.params.CTX_SNAP, sig):
            return
        self._add_sig(core, keys[pos], sig)

    def _add_sig(self, core, pk, sig):
        wire.keep_sig(self.sigs, core, pk, sig)
        self._try_finish(core)

    def _try_finish(self, core):
        k, keys = self.chain.oracles()
        d = {keys.index(pk): s for pk, s in self.sigs.get(core, {}).items() if pk in keys}
        if len(d) >= k and core not in self.finished:
            pc = build.parse_core(core)
            use = sorted(d)[:k]
            if len(use) < k:
                return
            sn = codec.Snapshot(pc[3], pc[4], pc[6], pc[7], sum(1 << p for p in use), [d[p] for p in use],
                                pc[5], pc[0], pc[1], pc[2])
            if sn.core != core:
                return
            fin = Fin(sn, core)
            self.finished[core] = fin
            wire.keep_newest(self.finished, wire.KEPT_FINISHED)
            self.log("finished", export_time=sn.export_time, core_sha3=build.sha3(core).hex(),
                     signers=sn.signers, confirms=len(sn.confirms), entries=len(sn.entries))
            self._hand_in(fin, first=True)

    def _on_snapshot(self, msg):
        raw = bytes.fromhex(msg["hex"])
        r = _Reader(raw)
        sn = _frame_snapshot(r)
        if r.pos != r.end or sn.export_time <= self.chain.tip_state().sci.last_export:
            return
        k, keys = self.chain.oracles()
        if sn.signers >> len(keys) or bin(sn.signers).count("1") < k:
            return
        for pos, sig in zip(sn.signer_positions(), sn.sigs):
            if not crypto.verify(keys[pos], self.params.CHAIN_ID + sn.core, self.params.CTX_SNAP, sig):
                return
        if sn.core in self.finished:
            return
        fin = Fin(sn, sn.core)
        fin.sent_tip = self.tip
        fin.peers_sent = True
        self.finished[sn.core] = fin
        wire.keep_newest(self.finished, wire.KEPT_FINISHED)
        self.log("finished", export_time=sn.export_time, core_sha3=build.sha3(sn.core).hex(),
                 signers=sn.signers, confirms=len(sn.confirms), entries=len(sn.entries), received=True)

    def _hand_in(self, fin, first=False):
        if not self._passes(fin.snap):
            return
        hx = fin.snap.encode().hex()
        self.sender.post(self.node + "/snapshot", {"hex": hx})
        fin.sent_tip = self.tip
        if not fin.peers_sent:
            fin.peers_sent = True
            self.send_all("/oracle/snapshot", {"hex": hx})
        self.log("handed_in", export_time=fin.export_time, core_sha3=build.sha3(fin.core).hex())

    def _handin_finished(self):
        for fin in list(self.finished.values()):
            if fin.export_time <= self.chain.tip_state().sci.last_export:
                continue
            if fin.sent_tip is None or self.tip >= fin.sent_tip + 3:
                self._hand_in(fin)

    # ------------------------------------------------------------ status
    def status(self):
        with self.lk:
            st = self.chain.tip_state()
            tt = self._turn(self.clock.now())
            F = self.files.get(self.newest)
            return {"position": self.pos, "tip": self.tip, "newest_export": self.newest,
                    "ready": bool(F is not None and self.clock.now() >= F.ready_at),
                    "held": {"requests": len(self.store.req), "keeps": len(self.store.keep)},
                    "set_aside": self.store.aside_count(),
                    "last_export": st.sci.last_export,
                    "finished": [{"export_time": f.export_time, "core_sha3": build.sha3(f.core).hex(),
                                  "signers": bin(f.snap.signers).count("1")} for f in self.finished.values()]}

    def start(self):
        """Returns the threads that must go on for as long as the program does."""
        self.store.load()
        # first sight of the chain, then the threads
        while not self.stop and net.get_json(self.node + "/tip?view=" + self.view) is None:
            time.sleep(0.2)
        # one sync() makes at most 50 rounds: part way, the state can still show an older oracle set
        idle = 0
        while not self.stop:
            before = self.chain.tip_id()
            self.chain.sync(self.lk)
            if self.chain.synced:
                break
            idle = idle + 1 if self.chain.tip_id() == before else 0
            if idle == 50:        # nothing gained for ten seconds: say why, and go on with what there is
                self.log("error", where="chain",
                         what=self.chain.error or "no blocks from the node above height %d" % self.chain.tip)
                self.chain.error = None
                break
            time.sleep(0.2)
        with self.lk:
            self.follow_list()    # a key that is not in the list (yet) is no reason to stop
        threads = [threading.Thread(target=fn, name=fn.__name__, daemon=True)
                   for fn in (self.store.worker, self.chain_loop, self.fetch_loop, self.tick_loop)]
        for t in threads:
            t.start()
        return threads
