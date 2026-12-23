"""Fetcher A: the oracle program (08 sections 9 and 10, PROTOCOL.md)."""
import hashlib
import json
import os
import queue
import sys
import threading
import time
import urllib.request
from email.utils import parsedate_to_datetime

from goose3 import crypto, get_params
from goose3.codec import _frame_snapshot, _Reader
from goose3.errors import BlockError
from goose3.science import check_snapshot

from .. import wire
from ..eventlog import EventLog, say
from . import core as C
from . import kxml, recs
from .chainview import ChainView
from .store import Store, sender_of

DEFAULT_KNOBS = {"ready_delay": 1200, "turn_length": 300, "copy_life": 300, "export_period": 14400,
                 "fetch_every": 120, "future_limit": 600, "base_step": 120, "base_depth": 12,
                 "request_life_blocks": 40320, "made_ahead": 12, "per_sender_queue": 4, "fixed_set": True}


class Clock:
    def __init__(self, c):
        self.v0, self.r0, self.scale, self.skew = c["v0"], c["r0"], c["scale"], c.get("skew", 0.0)

    def now(self):
        return self.v0 + (time.time() - self.r0) * self.scale + self.skew


class Log:
    def __init__(self, path, clock):
        self.f = EventLog(path)
        self.clock, self.lock = clock, threading.Lock()

    def ev(self, name, **kw):
        d = {"ev": name, "vt": round(self.clock.now(), 3)}
        d.update(kw)
        line = json.dumps(d) + "\n"
        with self.lock:
            try:
                self.f.write(line)
            except OSError:
                pass                          # a full disk costs log lines, it must not end the loop that logs


class Outbox:
    """One thread and one bounded queue for each target: messages are one-way, nothing waits for a reply. A
    message to an oracle that did not get in is sent again a few times (wire.Resend)."""

    def __init__(self, own_pos):
        self.own, self.qs = own_pos, {}

    def post(self, key, url, obj):
        self.put(key, wire.Message(url, obj, {}))

    def put(self, key, m):
        q = self.qs.get(key)
        if q is None:
            q = self.qs[key] = queue.Queue(maxsize=300)
            q.again = wire.Resend()
            threading.Thread(target=self._run, args=(q,), daemon=True).start()
        q.again.add(m)
        try:
            q.put_nowait(m)
        except queue.Full:
            try:
                q.get_nowait()
                q.put_nowait(m)
            except Exception:
                pass

    def _run(self, q):
        while True:
            try:
                new = [q.get(timeout=q.again.left())]
            except queue.Empty:
                new = []
            for m in new + q.again.due():
                try:
                    if not m.ready():
                        continue
                    req = urllib.request.Request(m.url, data=m.body, method="POST", headers=m.headers)
                    with wire.NO_REDIRECT.open(req, timeout=20) as r:
                        wire.read_capped(r, 65536)
                except Exception as e:
                    if wire.refused(e) and isinstance(m, wire.PeerMessage):
                        q.again.refused(m)


class FileData:
    def __init__(self, export_time, file_hash, users, user_lm, ready_at):
        self.export_time, self.file_hash, self.users = export_time, file_hash, users
        self.user_lm, self.ready_at = user_lm, ready_at


class Copy:
    """A signer's fixed set for one proposer (or a proposer's own): taken at one moment."""

    def __init__(self, E, t, taken, held):
        self.E, self.t, self.taken = E, t, taken
        self.fixed = list(held)
        self.sent = {}                    # raw -> Rec: what joined the fixed set in this turn
        self.theirs = set()               # raw: of those, the ones the proposer sent
        # the user IDs and records that answers named or carried for one core, and the answer that no
        # proposal has come back for yet: (its user IDs, the tip it was sent at)
        self.answered_core, self.answered, self.open = None, set(), None
        self.signed = set()


class Prop:
    pass


def _get(url, timeout=10, limit=wire.MAX_TABLES_FILE, deadline=wire.TABLES_DEADLINE):
    """A GET of one of Kessler's files: status 200 only (a redirect is an error), at most limit bytes,
    and the whole download, status line and headers included, within deadline seconds."""
    end = time.monotonic() + deadline
    with wire.open_until(urllib.request.Request(url), timeout, end) as r:
        if r.status != 200:
            raise IOError("%s answered %d" % (url, r.status))
        return wire.read_capped(r, limit, end), r.headers


def _lm(headers):
    v = headers.get("Last-Modified")
    return int(parsedate_to_datetime(v).timestamp())


class Fetcher:
    def __init__(self, conf):
        self.conf = conf
        self.knobs = dict(DEFAULT_KNOBS)
        self.knobs.update(conf.get("knobs", {}))
        self.params = get_params(conf.get("net", "goosecoin-3-test"), genesis_time=conf["genesis_time"],
                                 **conf.get("params_overrides", {}))
        self.clock = Clock(conf["clock"])
        os.makedirs(conf["data_dir"], exist_ok=True)
        self.log = Log(os.path.join(conf["data_dir"], "events.jsonl"), self.clock)
        self.pk, self.sk = crypto.wallet_keys(bytes.fromhex(conf["secret_hex"]))
        self.noted = None                 # what was last said about the oracle list
        self.seat = wire.Seat((), None, {})      # the list in force, my position in it and the peers' addresses
        self.out = Outbox(int(conf["position"]))
        self.chain = ChainView(self.params, conf["node"], conf.get("view", "a"), self.knobs["base_step"])
        self.store = Store(self, os.path.join(conf["data_dir"], "records.json"))
        self.files = {}
        self.newest_export = 0
        self.inbox = []
        self.inbox_lock = threading.Lock()
        self.wake = threading.Event()
        self.stop = threading.Event()
        self.sigs = {}                    # core -> {oracle key: sig}
        self.finished = []                # dicts: snap, core, E, assembled, handed_tip
        self.finished_cores = set()
        self.copies = {}                  # proposer position -> Copy
        self.pt = None                    # my own proposer turn
        self.pending = {}                 # proposer position -> proposal waiting for items 2 to 5
        self.ready_logged = set()
        self.abuse_done = set()
        self.passed = set()
        self.pass_buf = []
        self.last_check = {}
        self.next_fetch = 0.0
        self.last_tip = -1
        self.last_status_ready = False
        self._passes_cache = {}
        self.refresh_idx()

    # ------------------------------------------------------------ the Store's context
    pos = property(lambda self: self.seat.pos)
    peers = property(lambda self: self.seat.peers)

    @property
    def params_(self):
        return self.params

    def pub(self):
        return self.chain.pub

    def newest_file(self):
        return self.files.get(self.newest_export)

    def event(self, name, **kw):
        self.log.ev(name, **kw)

    def pass_on(self, rec, origin):
        """08 10.3: a record taken or set aside is passed on once to the other oracles. origin: the key of the oracle
        it came from, or None."""
        if rec.h in self.passed:
            return
        self.passed.add(rec.h)
        self.pass_buf.append((rec, origin))

    def flush_pass(self):
        buf, self.pass_buf = self.pass_buf, []
        if not buf:
            return
        for j in self.peers:
            lst = [r.wire() for r, o in buf if o != self.seat.keys[j]]
            for i in range(0, len(lst), 40):
                self.peer_post(j, "/oracle/records", {"records": lst[i:i + 40]})

    # ------------------------------------------------------------ sending
    def peer_post(self, j, path, obj):
        """One message to oracle j, signed for the wire (PROTOCOL.md 3a)."""
        m = wire.PeerMessage(self, j, path, obj)
        self.out.put(m.address, m)

    def send_all(self, path, obj):
        for j in self.peers:
            self.peer_post(j, path, obj)

    # ------------------------------------------------------------ files (Fetch)
    def do_fetch(self):
        now = self.clock.now()
        k = self.knobs
        base = self.conf["kessler"].rstrip("/")
        try:
            tb, th = _get(base + "/stats/tables.xml")
            tlm = _lm(th)
            ut = kxml.parse_update_time(tb)
        except Exception:
            return
        if ut <= self.newest_export or ut in self.files:
            return
        if ut > now + k["future_limit"]:
            return
        try:
            ub, uh = _get(base + "/stats/user.gz", timeout=30, limit=wire.MAX_USER_GZ,
                          deadline=wire.USER_GZ_DEADLINE)
            ulm = _lm(uh)
            if ulm < tlm:
                return                    # the files are still being written
            data = wire.gunzip(ub)
            users = kxml.parse_user_file(data)
        except Exception:
            return
        fh = hashlib.sha3_256(data).digest()
        self.files[ut] = FileData(ut, fh, users, ulm, ulm + k["ready_delay"])
        self.newest_export = ut
        for e in [e for e in self.files if e < ut]:
            del self.files[e]
        self.log.ev("files", export_time=ut, file_hash=fh.hex(), users_in_file=len(users))
        self.store.maintain()

    # ------------------------------------------------------------ oracle list
    def oracle_list(self):
        pub = self.chain.pub
        k, keys = pub.state.sci.oracles_at(pub.tip + 1)
        return k, keys

    def head_peer(self, path, header):
        """The key of the peer that signed the head of a request, or None (wire.Door)."""
        return self.seat.signer(self.params, path, header)

    def refresh_idx(self):
        """The own position and the peers', from the oracle list in force on the chain (PROTOCOL.md 3b)."""
        pub, was = self.chain.pub, self.seat.keys
        self.seat, line = wire.place(self.chain.seats, pub.state.sci, pub.tip + 1, self.pk, self.conf)
        if self.chain.synced and line != self.noted:
            self.noted = line
            self.log.ev("note", msg=line)
            say("fetcher a: " + line, sys.stderr)
        if was not in ((), self.seat.keys):
            self.new_list()

    def new_list(self):
        """Another oracle list is in force, and a position may now name another oracle: the copies, proposals
        and own turn under way end. Signatures are kept by key and still count; a finished snapshot names
        positions, so one that no longer passes is dropped. Whatever has its signatures under this list is put
        together from them, also what was dropped before when the chain went back over a change."""
        for pos, c in self.copies.items():
            self.log.ev("copy_dropped", export_time=c.E, t=c.t, proposer=pos, why="new oracle list")
        self.copies, self.pending, self.last_check, self.pt = {}, {}, {}, None
        last = self.chain.pub.state.sci.last_export
        old = [f for f in self.finished if f["E"] > last and not self._passes(f)]
        self.finished_cores -= {f["core"] for f in old}
        self.finished = [f for f in self.finished if f["core"] in self.finished_cores]
        self._passes_cache.clear()
        k, keys = self.oracle_list()
        for core in [c for c, by in self.sigs.items() if sum(pk in keys for pk in by) >= k]:
            if C.parse_core(core)[0] > last:
                self.try_finish(core)

    # ------------------------------------------------------------ helpers
    def _passes(self, f):
        """Would this finished snapshot pass 08 section 4 in a block on my tip?"""
        pub = self.chain.pub
        key = (pub.tip, pub.tip_id, f["core"])
        v = self._passes_cache.get(key)
        if v is None:
            try:
                check_snapshot(self.params, pub.state, f["snap"], pub.tip + 1, pub.tip_time)
                v = True
            except BlockError:
                v = False
            except Exception:
                v = False
            if len(self._passes_cache) > 500:
                self._passes_cache.clear()
            self._passes_cache[key] = v
        return v

    def _finished_passing(self, E):
        return any(f["E"] == E and self._passes(f) for f in self.finished)

    def _records_of(self, fixed_list, extra):
        """The records of a turn: the fixed set (or, with the knob fixed_set false, all the records held at
        this moment) plus what came in the turn."""
        base = fixed_list if self.knobs["fixed_set"] else self.store.held_records()
        return list(base) + list(extra)

    def _build(self, E, base, records):
        fd = self.files[E]
        S = self.chain.state_at(base)
        if S is None:
            return None
        return C.build(self.params, self.knobs, S, base, fd, self.chain.pub.tip, records)

    def _abuse(self, E, built, base):
        if E in self.abuse_done:
            return
        self.abuse_done.add(E)
        S = self.chain.state_at(base)
        waiting = sum(1 for u in S.sci.users.values() if u.move_to != bytes(32))
        self.log.ev("abuse", export_time=E, first_links=built.first_links,
                    first_links_low_credit=built.first_links_low, moves_waiting=waiting,
                    top_senders=self.store.reset_senders())

    # ------------------------------------------------------------ the engine
    def tick(self):
        now = self.clock.now()
        pub0 = self.chain.pub
        changed = False
        if now >= self._next_poll:
            self._next_poll = now + self._poll_v
            try:
                changed = self.chain.sync()
            except Exception:
                changed = False
        pub = self.chain.pub
        tip_moved = (pub.tip, pub.tip_id) != (self.last_tip, getattr(self, "last_tip_id", None))
        if tip_moved:
            self.last_tip, self.last_tip_id = pub.tip, pub.tip_id
        if tip_moved or changed:
            self.refresh_idx()
            self.store.maintain()
        if now >= self.next_fetch:
            self.next_fetch = now + self.knobs["fetch_every"]
            self.do_fetch()
        fd = self.files.get(self.newest_export)
        if fd is not None and now >= fd.ready_at and fd.export_time not in self.ready_logged:
            self.ready_logged.add(fd.export_time)
            self.log.ev("ready", export_time=fd.export_time)
        self._drain_inbox()
        self.expire_copies(now)
        self.eval_pending(tip_moved, now)
        self.proposer_tick(now, tip_moved)
        self.rehand(now)
        self.flush_pass()
        self.save_records()

    _save_failed = False
    _save_retry = 0.0

    def save_records(self):
        """A save that fails (a full disk) must not stop the loop: it is tried again, once a second, and only
        the first failure of a run is logged, and said on stderr: a log on the same full disk cannot say it."""
        if self._save_failed and time.monotonic() < self._save_retry:
            return
        try:
            self.store.save()
            self._save_failed = False
        except OSError as e:
            self._save_retry = time.monotonic() + 1.0
            if not self._save_failed:
                self._save_failed = True
                self.log.ev("error", where="save", what=repr(e))
                try:
                    print("fetcher a: the held records could not be saved: %r" % e, file=sys.stderr, flush=True)
                except OSError:
                    pass

    _next_poll = 0.0

    @property
    def _poll_v(self):
        return min(1.0, 10.0 / self.clock.scale) * self.clock.scale

    def run(self):
        host, port = self.conf["listen"].rsplit(":", 1)
        global FET
        FET = self
        srv = wire.BoundedThreadingHTTPServer((host, int(port)), Handler,
                                              max_per_address=wire.per_address_cap(self.conf),
                                              door=wire.Door(self.conf, self.head_peer))
        srv.daemon_threads = True
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        threading.Thread(target=self.store.worker, args=(self.stop,), daemon=True).start()
        while not self.stop.is_set():
            try:
                self.tick()
            except Exception:
                import traceback
                self.log.ev("error", tb=traceback.format_exc())
            self.wake.wait(0.03)
            self.wake.clear()

    # ------------------------------------------------------------ inbox
    def put(self, kind, body, pk):
        """pk: the key of the peer that sent it. The list may change before the message is read."""
        with self.inbox_lock:
            self.inbox.append((kind, body, pk))
        self.wake.set()

    def _drain_inbox(self):
        with self.inbox_lock:
            items, self.inbox = self.inbox, []
        for kind, body, pk in items:
            frm = self.seat.peer(pk)
            if frm is None:
                continue
            try:
                getattr(self, "on_" + kind)(body, frm)
            except Exception:
                import traceback
                self.log.ev("error", where=kind, tb=traceback.format_exc())

    def _recs_in(self, body, frm):
        out = []
        for d in body.get("records", []):
            out.append(recs.parse_wire(d))
        # a record that arrives with a proposal or an answer is also handed in the ordinary way
        if frm is not None:
            for r in out:
                if r is not None:
                    self.store.submit(r.kind, r.raw, "oracle:%d" % frm, origin=self.seat.keys[frm])
        return out

    def on_records(self, body, frm):
        if frm not in self.peers:
            return
        for d in body.get("records", []):
            r = recs.parse_wire(d)
            if r is not None:
                self.store.submit(r.kind, r.raw, "oracle:%d" % frm, origin=self.seat.keys[frm])

    # ------------------------------------------------------------ signatures and finishing
    def on_signature(self, body, frm):
        core = bytes.fromhex(body["core"])
        pos = int(body["position"])
        sig = bytes.fromhex(body["sig"])
        pc = C.parse_core(core)
        if pc is None:
            return
        pub = self.chain.pub
        k, keys = self.oracle_list()
        if not (0 <= pos < len(keys)):
            return
        if pos == self.pos:
            return
        if pc[0] <= pub.state.sci.last_export:
            return
        if sig in self.sigs.get(core, {}).values():
            return
        if not crypto.verify(keys[pos], self.params.CHAIN_ID + core, self.params.CTX_SNAP, sig):
            return
        self.add_sig(core, keys[pos], sig)

    def add_sig(self, core, pk, sig):
        d = self.sigs.setdefault(core, {})
        d[pk] = sig
        self.try_finish(core)

    def try_finish(self, core):
        if core in self.finished_cores:
            return
        k, keys = self.oracle_list()
        d = {keys.index(pk): s for pk, s in self.sigs.get(core, {}).items() if pk in keys}
        if len(d) < k:
            return
        poss = sorted(d)
        raw = core + bytes([sum(1 << p for p in poss)]) + b"".join(d[p] for p in poss)
        snap = _frame_snapshot(_Reader(raw))
        pc = C.parse_core(core)
        f = {"snap": snap, "core": core, "E": pc[0], "assembled": True, "handed_tip": self.chain.pub.tip,
             "raw": raw, "signers": len(poss)}
        self.finished.append(f)
        self.finished_cores.add(core)
        self.prune_finished()
        sh = hashlib.sha3_256(core).hexdigest()
        self.log.ev("finished", export_time=pc[0], core_sha3=sh, signers=sum(1 << p for p in poss),
                    confirms=len(pc[3]), entries=len(pc[4]))
        self.hand_in(f)
        self.send_all("/oracle/snapshot", {"hex": raw.hex()})

    def hand_in(self, f):
        f["handed_tip"] = self.chain.pub.tip
        self.out.post("node", self.conf["node"].rstrip("/") + "/snapshot", {"hex": f["raw"].hex()})
        self.log.ev("handed_in", export_time=f["E"], core_sha3=hashlib.sha3_256(f["core"]).hexdigest())

    def rehand(self, now):
        pub = self.chain.pub
        for f in self.finished:
            if f["assembled"] and pub.tip - f["handed_tip"] >= 3 and pub.state.sci.last_export < f["E"] \
                    and self._passes(f):
                self.hand_in(f)

    def on_snapshot(self, body, frm):
        raw = bytes.fromhex(body["hex"])
        try:
            r = _Reader(raw)
            snap = _frame_snapshot(r)
            if r.pos != r.end:
                return
        except Exception:
            return
        core = snap.core
        if core in self.finished_cores:
            return
        pc = C.parse_core(core)
        if pc is None or pc[0] <= self.chain.pub.state.sci.last_export:
            return
        # only a snapshot whose k signatures all check is kept (08 section 3.2); one that does not
        # changes nothing, so it can never stand in for the real one
        k, keys = self.oracle_list()
        poss = snap.signer_positions()
        if snap.signers >> len(keys) or len(poss) < k or len(poss) != len(snap.sigs):
            return
        msg = self.params.CHAIN_ID + core
        for p, sg in zip(poss, snap.sigs):
            if not crypto.verify(keys[p], msg, self.params.CTX_SNAP, sg):
                return
        self.finished_cores.add(core)
        self.finished.append({"snap": snap, "core": core, "E": pc[0], "assembled": False,
                              "handed_tip": 0, "raw": raw, "signers": len(poss)})
        self.prune_finished()

    FINISHED_KEEP = 64

    def prune_finished(self):
        """Finished snapshots of exports the chain has passed are dropped, and at most FINISHED_KEEP stay."""
        done = self.chain.pub.state.sci.last_export
        keep = [f for f in self.finished if f["E"] > done][-self.FINISHED_KEEP:]
        if len(keep) != len(self.finished):
            self.finished = keep
            self.finished_cores = {f["core"] for f in keep}

    # ------------------------------------------------------------ signer: proposals (Check and sign)
    def on_proposal(self, body, frm):
        pr = Prop()
        try:
            pr.E, pr.t = int(body["export_time"]), int(body["t"])
            pr.core = bytes.fromhex(body["core"])
            pr.sig = bytes.fromhex(body["sig"])
            pr.bhash = bytes.fromhex(body["b_hash"])
        except Exception:
            return
        pr.parsed = C.parse_core(pr.core)
        pr.recs = [recs.parse_wire(d) for d in body.get("records", [])]
        pr.back = body.get("user_ids")
        pr.frm = frm
        pr.retry = "tip"
        pr.arrived = self.clock.now()
        # item 1
        k, keys = self.oracle_list()
        n = len(keys)
        pos = (pr.E // self.knobs["export_period"] + pr.t) % n if pr.t >= 0 else -1
        pr.proposer = pos
        sh = hashlib.sha3_256(pr.core).hexdigest()
        # a proposal counts only from the oracle whose turn it names: no other oracle can send an old one again
        if pr.parsed is None or pr.parsed[0] != pr.E or pos < 0 or self.pos in (None, pos) or frm != pos \
                or not crypto.verify(keys[pos], self.params.CHAIN_ID + pr.core, self.params.CTX_SNAP, pr.sig):
            self.log.ev("check", export_time=pr.E, t=pr.t, proposer=pos, core_sha3=sh, result="drop", item=1)
            return
        pr.base, pr.file_hash = pr.parsed[1], pr.parsed[2]
        # the records that come with a proposal are also handed in the ordinary way (the sender is an oracle)
        for r in pr.recs:
            if r is not None:
                self.store.submit(r.kind, r.raw, "oracle:%d" % pos, origin=self.seat.keys[frm])
        self.add_sig(pr.core, keys[pos], pr.sig)
        self.pending[pos] = pr
        self.eval_one(pos, pr)

    def _res(self, pr, result, item=None, uids=None):
        key = (pr.E, pr.t, pr.proposer, pr.core, result, item, tuple(uids or ()))
        if self.last_check.get(pr.proposer) != key:
            self.last_check[pr.proposer] = key
            kw = {}
            if item:
                kw["item"] = item
            if uids is not None:
                kw["user_ids"] = uids
            self.log.ev("check", export_time=pr.E, t=pr.t, proposer=pr.proposer,
                        core_sha3=hashlib.sha3_256(pr.core).hexdigest(), result=result, **kw)
        return result

    def eval_pending(self, tip_moved, now):
        for pos, pr in list(self.pending.items()):
            if pr.retry == "time" or tip_moved:
                self.eval_one(pos, pr)

    def _drop_pending(self, pos, pr):
        if self.pending.get(pos) is pr:
            del self.pending[pos]

    def eval_one(self, pos, pr):
        """Check and sign, items 2 to 5 (item 1 passed at arrival), once the oracle is ready."""
        now = self.clock.now()
        pub = self.chain.pub
        k = self.knobs
        fd = self.files.get(pr.E)
        if self.newest_export > pr.E or pub.state.sci.last_export >= pr.E:
            self._res(pr, "drop", 2 if self.newest_export > pr.E else None)
            self._drop_pending(pos, pr)
            return
        if fd is None or now < fd.ready_at:
            pr.retry = "time"
            self._res(pr, "wait", 2)
            return
        if fd.file_hash != pr.file_hash:
            self._res(pr, "drop", 2)
            self._drop_pending(pos, pr)
            return
        # the copy (the signer's fixed set)
        c = self.copies.get(pos)
        if c is None or (c.E, c.t) != (pr.E, pr.t):
            if c is not None:
                self.log.ev("copy_dropped", export_time=c.E, t=c.t, proposer=pos, why="new turn")
            c = Copy(pr.E, pr.t, now, self.store.held_records())
            self.copies[pos] = c
            self.log.ev("copy", role="signer", export_time=pr.E, t=pr.t, proposer=pos, records=len(c.fixed))
        pr.retry = "tip"
        if c.open is not None and pr.back == c.open[0]:
            c.open = None
        for r in pr.recs:
            if r is not None:
                c.sent[r.raw] = r
                c.theirs.add(r.raw)
        # item 3
        base, tip = pr.base, pub.tip
        ok3 = (base % k["base_step"] == 0 and base >= self.params.GENESIS_HEIGHT and base <= tip
               and self.chain.id_at(base) == pr.bhash and tip - base >= k["base_depth"]
               and tip - base < self.params.SNAP_AGE_BLOCKS and not self.chain.flagged_above(base)
               and self.chain.state_at(base) is not None)
        if not ok3:
            self._res(pr, "wait", 3)
            return
        # item 4
        for r in pr.recs:
            if r is None or not recs.sigs_ok(self.params, r) or r.made > tip:
                self._res(pr, "wait", 4)
                return
        # item 5. 08 §9 Check and sign (g, 2026-11-30, closes Q3b-2): a keep record this oracle holds
        # now for a user whose waiting move the proposal completes joins the records of the turn, also
        # when it came after the copy was taken. The build then differs and the answer carries it.
        S_b = self.chain.state_at(base)
        for (u, a, how) in pr.parsed[3]:
            U = S_b.sci.user(u) if how == 0 else None
            if U is None or U.move_to != a:
                continue
            with self.store.lock:
                kr = self.store.keep.get(u)
            if (kr is not None and kr.raw not in c.sent and kr.made <= tip
                    and kr.made >= U.move_at - self.params.REBIND_BLOCKS and kr.obj.addr == U.addr):
                c.sent[kr.raw] = kr
                self.log.ev("keep_added", export_time=pr.E, t=pr.t, proposer=pos, user_id=u)
        built = self._build(pr.E, base, self._records_of(c.fixed, c.sent.values()))
        self._abuse(pr.E, built, base)
        if built.core == pr.core:
            sig = crypto.sign(self.sk, self.params.CHAIN_ID + pr.core, self.params.CTX_SNAP)
            first = pr.core not in c.signed
            c.signed.add(pr.core)
            self._res(pr, "signed")
            if first:
                self.log.ev("signed", export_time=pr.E, t=pr.t, proposer=pos,
                            core_sha3=hashlib.sha3_256(pr.core).hexdigest())
            self.add_sig(pr.core, self.pk, sig)
            self.send_all("/oracle/signature", {"core": pr.core.hex(), "position": self.pos, "sig": sig.hex()})
            self._drop_pending(pos, pr)
            return
        # One part: the first user IDs that no answer for this core has named yet, or for which there is a
        # record that none has carried. The next part goes out when the proposal for this one has come back. If
        # the tip moves first, a message was lost or is slow, and this part is asked for again.
        if c.open is not None and c.open[1] == pub.tip_id:
            self._res(pr, "wait", 5)
            return
        if c.answered_core != pr.core:
            c.answered_core, c.answered = pr.core, set()
        if c.open is not None:
            c.answered.difference_update(c.open[0])
            c.open = None
        part, rs = [], []
        for u in C.differing_uids(pr.parsed, C.parse_core(built.core)):
            mine = [r for r in built.used([u]) if r.raw not in c.theirs]
            if u not in c.answered or any(r.raw not in c.answered for r in mine):
                part.append(u)
                rs += mine
                if len(part) == wire.PART_USERS:
                    break
        if not part:
            self._res(pr, "wait", 5)
            return
        c.answered.update(part, (r.raw for r in rs))
        c.open = (part, pub.tip_id)
        self._res(pr, "answer", 5, part)
        if pos in self.peers:
            self.peer_post(pos, "/oracle/answer", {
                "export_time": pr.E, "t": pr.t, "core": pr.core.hex(), "user_ids": part,
                "records": [r.wire() for r in rs]})

    def expire_copies(self, now):
        for pos, p in list(self.pending.items()):
            if now - p.arrived >= self.knobs["copy_life"]:
                del self.pending[pos]
        for pos, c in list(self.copies.items()):
            if not isinstance(pos, int):
                continue
            why = None
            if now - c.taken >= self.knobs["copy_life"]:
                why = "life"
            elif self.newest_export > c.E:
                why = "newer export"
            elif self.chain.pub.state.sci.last_export >= c.E:
                why = "export done"
            if why:
                self.log.ev("copy_dropped", export_time=c.E, t=c.t, proposer=pos, why=why)
                del self.copies[pos]
                p = self.pending.get(pos)
                if p is not None and (p.E, p.t) == (c.E, c.t):
                    del self.pending[pos]

    # ------------------------------------------------------------ proposer (Propose)
    def current_turn(self, now):
        fd = self.files.get(self.newest_export)
        if fd is None or now < fd.ready_at:
            return None
        if self.chain.pub.state.sci.last_export >= fd.export_time:
            return None
        return fd, int((now - fd.ready_at) // self.knobs["turn_length"])

    def proposer_tick(self, now, tip_moved, answered=None):
        ct = self.current_turn(now)
        pub = self.chain.pub
        if ct is None or self.pos is None:
            if self.pt is not None:
                self.log.ev("copy_dropped", role="proposer", export_time=self.pt.E, t=self.pt.t,
                            proposer=self.pos, why="turn ended")
                self.pt = None
            return
        fd, t = ct
        k, keys = self.oracle_list()
        mine = (fd.export_time // self.knobs["export_period"] + t) % len(keys) == self.pos
        pt = self.pt
        if pt is not None and (not mine or (pt.E, pt.t) != (fd.export_time, t)):
            self.log.ev("copy_dropped", role="proposer", export_time=pt.E, t=pt.t, proposer=self.pos,
                        why="turn ended")
            self.pt = pt = None
        if not mine:
            return
        if self._finished_passing(fd.export_time):
            return
        if pt is None:
            pt = self.pt = Prop()
            pt.E, pt.t = fd.export_time, t
            pt.fixed = self.store.held_records()
            pt.answers = {}
            pt.base = None
            pt.last_core = None
            pt.proposed = set()
            pt.built_tip = None
            self.log.ev("copy", role="proposer", export_time=pt.E, t=pt.t, proposer=self.pos,
                        records=len(pt.fixed))
        # base_height: keep it while B is on the best chain, nothing above it is a snapshot and its state is kept
        if pt.base is not None and not (pt.base <= pub.tip and self.chain.id_at(pt.base) == pt.bid
                                        and not self.chain.flagged_above(pt.base)
                                        and self.chain.state_at(pt.base) is not None):
            pt.base = None
        if pt.base is None:
            b = C.pick_base(self.params, pub.tip, self.chain.newest_flag(), self.knobs)
            if b is None or self.chain.state_at(b) is None:
                return
            pt.base, pt.bid = b, self.chain.id_at(b)
            pt.built_tip = None
        if pt.built_tip == (pub.tip, pub.tip_id) and answered is None:
            return
        pt.built_tip = (pub.tip, pub.tip_id)
        built = self._build(pt.E, pt.base, self._records_of(pt.fixed, pt.answers.values()))
        self._abuse(pt.E, built, pt.base)
        core = built.core
        if answered is None:
            if core == pt.last_core:
                return
            self._propose(pt, built)
        else:
            frm, uids, had = answered
            uids = sorted(set(uids))[:wire.PART_USERS]
            part = [r.wire() for r in built.used(uids) if r.raw not in had]
            self._propose(pt, built, None if core != pt.last_core else [frm],
                          (frm, {"user_ids": uids, "records": part}))

    def _propose(self, pt, built, only=None, back=(None, {})):
        """The proposal carries no records. Only the one that goes back to an oracle after its answer does:
        `back` is that oracle and what its message has more than the others."""
        core = built.core
        pt.last_core = core
        pt.proposed.add(core)
        sig = crypto.sign(self.sk, self.params.CHAIN_ID + core, self.params.CTX_SNAP)
        self.add_sig(core, self.pk, sig)
        to = sorted(j for j in self.peers if only is None or j in only)
        for j in to:
            msg = {"export_time": pt.E, "t": pt.t, "core": core.hex(), "sig": sig.hex(), "b_hash": pt.bid.hex(),
                   "records": []}
            if j == back[0]:
                msg.update(back[1])
            self.peer_post(j, "/oracle/proposal", msg)
        pc = C.parse_core(core)
        self.log.ev("propose", export_time=pt.E, t=pt.t, base_height=pt.base,
                    core_sha3=hashlib.sha3_256(core).hexdigest(), confirms=len(pc[3]), entries=len(pc[4]), to=to)

    def on_answer(self, body, frm):
        pt = self.pt
        if frm not in self.peers or pt is None:
            return
        try:
            E, t = int(body["export_time"]), int(body["t"])
            core = bytes.fromhex(body["core"])
            uids = [int(u) for u in body["user_ids"]]
        except Exception:
            return
        if (E, t) != (pt.E, pt.t) or core not in pt.proposed:
            return
        had = {r.raw: r for r in self._recs_in(body, frm) if r is not None}
        pt.answers.update(had)
        self.proposer_tick(self.clock.now(), False, answered=(frm, uids, had))

    # ------------------------------------------------------------ status
    def status(self):
        pub = self.chain.pub
        fd = self.files.get(self.newest_export)
        nreq, nkeep, aside = self.store.counts()
        return {"position": self.pos, "tip": pub.tip, "newest_export": self.newest_export,
                "ready": bool(fd and self.clock.now() >= fd.ready_at),
                "held": {"requests": nreq, "keeps": nkeep}, "set_aside": aside,
                "finished": [{"export_time": f["E"], "core_sha3": hashlib.sha3_256(f["core"]).hexdigest(),
                              "signers": f["signers"]} for f in self.finished]}


FET = None


class Handler(wire.DeadlineHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    _send = wire.DeadlineHandler.send_answer

    def do_GET(self):
        if self.path.split("?")[0] == "/status":
            return self._send(200, FET.status())
        self._send(404, {"error": "no route"})

    def do_POST(self):
        path = self.path.split("?")[0]
        try:
            n = wire.content_length(self.headers.get("Content-Length"),
                                    wire.body_limit(path, self.header("X-Goose-From"), FET.peers))
        except Exception:
            self.close_connection = True
            return self._send(413, {"error": "body missing its length or too large"})
        if not self.room_for(n):
            return self._send(503, wire.BUSY)
        raw = self.read_body(n)
        if path in wire.ORACLE_ROUTES:
            # PROTOCOL.md 3a: the sender is the oracle whose key signed the message, never a bare header
            seat = FET.seat
            try:
                frm, obj = wire.open_message(FET.params, seat.keys, seat.pos, path, raw, self.header)
            except Exception:
                return self._send(400, {"error": "bad json"})
            if frm not in seat.peers:
                return self._send(403, {"error": "not signed by an oracle of the list"})
            FET.put(path[len("/oracle/"):], obj, seat.keys[frm])
            return self._send(200, {"queued": True})
        try:
            obj = json.loads(raw or b"{}")
        except Exception:
            return self._send(400, {"error": "bad json"})
        if path == "/submit":
            try:
                kind, raw = obj["type"], bytes.fromhex(obj["hex"])
            except Exception:
                return self._send(400, {"error": "bad body"})
            sender = sender_of(wire.client_address(FET.conf, self.header, self.client_address[0]))
            res, why = FET.store.submit(kind, raw, sender, wait=3.0)
            return self._send(200, {"result": res, "reason": why})
        self._send(404, {"error": "no route"})
