"""Fetcher A: the oracle program (08 sections 9 and 10, PROTOCOL.md)."""
import hashlib
import json
import os
import queue
import threading
import time
import urllib.request
from email.utils import parsedate_to_datetime

from goose3 import crypto, get_params
from goose3.codec import _frame_snapshot, _Reader
from goose3.errors import BlockError
from goose3.science import check_snapshot

from .. import wire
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
        self.f = open(path, "a", buffering=1)
        self.clock, self.lock = clock, threading.Lock()

    def ev(self, name, **kw):
        d = {"ev": name, "vt": round(self.clock.now(), 3)}
        d.update(kw)
        with self.lock:
            self.f.write(json.dumps(d) + "\n")


class Outbox:
    """One thread and one bounded queue for each target: messages are one-way, nothing waits for a reply."""

    def __init__(self, own_pos):
        self.own, self.qs = own_pos, {}

    def post(self, key, url, obj, headers=None):
        q = self.qs.get(key)
        if q is None:
            q = self.qs[key] = queue.Queue(maxsize=300)
            threading.Thread(target=self._run, args=(q,), daemon=True).start()
        try:
            q.put_nowait((url, obj, headers))
        except queue.Full:
            try:
                q.get_nowait()
                q.put_nowait((url, obj, headers))
            except Exception:
                pass

    def _run(self, q):
        while True:
            url, obj, extra = q.get()
            try:
                body = json.dumps(obj).encode()
                hdr = {"Content-Type": "application/json"}
                hdr.update(extra or {})
                req = urllib.request.Request(url, data=body, method="POST", headers=hdr)
                end = time.monotonic() + 20
                with wire.NO_REDIRECT.open(req, timeout=20) as r:
                    wire.read_capped(r, 65536, end)
            except Exception:
                pass


class FileData:
    def __init__(self, export_time, file_hash, users, user_lm, ready_at):
        self.export_time, self.file_hash, self.users = export_time, file_hash, users
        self.user_lm, self.ready_at = user_lm, ready_at


class Copy:
    """A signer's fixed set for one proposer (or a proposer's own): taken at one moment."""

    def __init__(self, E, t, taken, held):
        self.E, self.t, self.taken = E, t, taken
        self.fixed = list(held)
        self.sent = {}                    # raw -> Rec: what the proposer sent in this turn
        self.answered_uids, self.answered_raw = set(), set()
        self.signed = set()


class Prop:
    pass


def _get(url, timeout=10, limit=wire.MAX_TABLES_FILE, deadline=wire.TABLES_DEADLINE):
    """A GET of one of Kessler's files: status 200 only (a redirect is an error), at most limit bytes,
    and the whole download within deadline seconds."""
    end = time.monotonic() + deadline
    with wire.NO_REDIRECT.open(url, timeout=timeout) as r:
        if r.status != 200:
            raise IOError("%s answered %d" % (url, r.status))
        return wire.read_capped(r, limit, end), r.headers


def _lm(headers):
    v = headers.get("Last-Modified")
    return int(parsedate_to_datetime(v).timestamp())


class Fetcher:
    def __init__(self, conf):
        self.conf = conf
        self.pos = int(conf["position"])
        self.knobs = dict(DEFAULT_KNOBS)
        self.knobs.update(conf.get("knobs", {}))
        self.params = get_params(conf.get("net", "goosecoin-3-test"), genesis_time=conf["genesis_time"],
                                 **conf.get("params_overrides", {}))
        self.clock = Clock(conf["clock"])
        os.makedirs(conf["data_dir"], exist_ok=True)
        self.log = Log(os.path.join(conf["data_dir"], "events.jsonl"), self.clock)
        self.pk, self.sk = crypto.wallet_keys(bytes.fromhex(conf["secret_hex"]))
        self.peers = {int(k): v for k, v in conf.get("peers", {}).items() if int(k) != self.pos}
        self.out = Outbox(self.pos)
        self.chain = ChainView(self.params, conf["node"], conf.get("view", "a"))
        self.store = Store(self, os.path.join(conf["data_dir"], "records.json"))
        self.files = {}
        self.newest_export = 0
        self.inbox = []
        self.inbox_lock = threading.Lock()
        self.wake = threading.Event()
        self.stop = threading.Event()
        self.sigs = {}                    # core -> {position: sig}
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
        self.my_idx = None
        self.next_fetch = 0.0
        self.last_tip = -1
        self.last_status_ready = False
        self._passes_cache = {}

    # ------------------------------------------------------------ the Store's context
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
        """08 10.3: a record taken or set aside is passed on once to the other oracles."""
        if rec.h in self.passed:
            return
        self.passed.add(rec.h)
        self.pass_buf.append((rec, origin))

    def flush_pass(self):
        buf, self.pass_buf = self.pass_buf, []
        if not buf:
            return
        for j, url in self.peers.items():
            lst = [r.wire() for r, o in buf if o != j]
            for i in range(0, len(lst), 40):
                self.peer_post(j, "/oracle/records", {"records": lst[i:i + 40]})

    # ------------------------------------------------------------ sending
    def peer_post(self, j, path, obj):
        """One message to oracle j, signed for the wire (PROTOCOL.md 3a)."""
        self.out.post(j, self.peers[j] + path, obj, wire.sign_headers(self.params, self.sk, self.pos, j, path, obj))

    def send_all(self, path, obj, only=None):
        to = []
        for j in self.peers:
            if only is not None and j not in only:
                continue
            self.peer_post(j, path, obj)
            to.append(j)
        return sorted(to)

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

    def refresh_idx(self):
        k, keys = self.oracle_list()
        idx = keys.index(self.pk) if self.pk in keys else None
        if idx != self.my_idx:
            if idx is None or idx != self.pos:
                self.log.ev("note", msg="my key is at position %r of the oracle list, configured %d" % (idx, self.pos))
            self.my_idx = idx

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
        self.store.save()

    _next_poll = 0.0

    @property
    def _poll_v(self):
        return min(1.0, 10.0 / self.clock.scale) * self.clock.scale

    def run(self):
        host, port = self.conf["listen"].rsplit(":", 1)
        global FET
        FET = self
        srv = wire.BoundedThreadingHTTPServer((host, int(port)), Handler,
                                              max_per_address=wire.per_address_cap(self.conf))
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
    def put(self, kind, body, frm):
        with self.inbox_lock:
            self.inbox.append((kind, body, frm))
        self.wake.set()

    def _drain_inbox(self):
        with self.inbox_lock:
            items, self.inbox = self.inbox, []
        for kind, body, frm in items:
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
                    self.store.submit(r.kind, r.raw, "oracle:%d" % frm, origin=frm)
        return out

    def on_records(self, body, frm):
        if frm not in self.peers:
            return
        for d in body.get("records", []):
            r = recs.parse_wire(d)
            if r is not None:
                self.store.submit(r.kind, r.raw, "oracle:%d" % frm, origin=frm)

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
        if pos == self.my_idx:
            return
        if pc[0] <= pub.state.sci.last_export:
            return
        if sig in self.sigs.get(core, {}).values():
            return
        if not crypto.verify(keys[pos], self.params.CHAIN_ID + core, self.params.CTX_SNAP, sig):
            return
        self.add_sig(core, pos, sig)

    def add_sig(self, core, pos, sig):
        if core in self.finished_cores:
            return
        d = self.sigs.setdefault(core, {})
        d[pos] = sig
        unfinished = [c for c in self.sigs if c not in self.finished_cores]
        if len(unfinished) > 64:
            # Evict oldest low-sig-count unfinished cores first so 1-sig spam cannot evict a k-1-sig core.
            drop_n = len(unfinished) - 32
            for idx, c in sorted(enumerate(unfinished), key=lambda x: (len(self.sigs[x[1]]), x[0]))[:drop_n]:
                if c != core:
                    del self.sigs[c]
        self.try_finish(core)

    def try_finish(self, core):
        if core in self.finished_cores:
            return
        k, keys = self.oracle_list()
        d = self.sigs.get(core, {})
        d = {p: s for p, s in d.items() if p < len(keys)}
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
        self.sigs.pop(core, None)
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
        self.sigs.pop(core, None)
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
        pr.frm = frm
        pr.retry = "tip"
        pr.arrived = self.clock.now()
        # item 1
        k, keys = self.oracle_list()
        n = len(keys)
        pos = (pr.E // self.knobs["export_period"] + pr.t) % n if pr.t >= 0 else -1
        pr.proposer = pos
        sh = hashlib.sha3_256(pr.core).hexdigest()
        if pr.parsed is None or pr.parsed[0] != pr.E or pos < 0 or pos == self.my_idx \
                or (frm is not None and frm != pos) \
                or not crypto.verify(keys[pos], self.params.CHAIN_ID + pr.core, self.params.CTX_SNAP, pr.sig):
            self.log.ev("check", export_time=pr.E, t=pr.t, proposer=pos, core_sha3=sh, result="drop", item=1)
            return
        pr.base, pr.file_hash = pr.parsed[1], pr.parsed[2]
        # the records that come with a proposal are also handed in the ordinary way (the sender is an oracle)
        for r in pr.recs:
            if r is not None:
                self.store.submit(r.kind, r.raw, "oracle:%d" % pos, origin=frm)
        self.add_sig(pr.core, pos, pr.sig)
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
        # the copy (the signer's fixed set): never let an older proposal turn replace a newer one
        c = self.copies.get(pos)
        if c is not None and (pr.E, pr.t) < (c.E, c.t):
            self._res(pr, "drop", 1)
            self._drop_pending(pos, pr)
            return
        if c is None or (c.E, c.t) != (pr.E, pr.t):
            if c is not None:
                self.log.ev("copy_dropped", export_time=c.E, t=c.t, proposer=pos, why="new turn")
            c = Copy(pr.E, pr.t, now, self.store.held_records())
            self.copies[pos] = c
            self.log.ev("copy", role="signer", export_time=pr.E, t=pr.t, proposer=pos, records=len(c.fixed))
        pr.retry = "tip"
        for r in pr.recs:
            if r is not None:
                c.sent[r.raw] = r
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
            self.add_sig(pr.core, self.my_idx, sig)
            self.send_all("/oracle/signature", {"core": pr.core.hex(), "position": self.my_idx, "sig": sig.hex()})
            self._drop_pending(pos, pr)
            return
        uids = C.differing_uids(pr.parsed, C.parse_core(built.core))
        turn = self._records_of(c.fixed, c.sent.values())
        want = set(uids)
        rs = {}
        for r in turn:
            if r.uid in want:
                rs[r.raw] = r
        new = (want - c.answered_uids) or (set(rs) - c.answered_raw)
        if not new:
            self._res(pr, "wait", 5)
            return
        c.answered_uids |= want
        c.answered_raw |= set(rs)
        self._res(pr, "answer", 5, uids)
        if pos in self.peers:
            self.peer_post(pos, "/oracle/answer", {
                "export_time": pr.E, "t": pr.t, "core": pr.core.hex(), "user_ids": uids,
                "records": [r.wire() for r in rs.values()]})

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
        if ct is None or self.my_idx is None:
            if self.pt is not None:
                self.log.ev("copy_dropped", role="proposer", export_time=self.pt.E, t=self.pt.t,
                            proposer=self.pos, why="turn ended")
                self.pt = None
            return
        fd, t = ct
        k, keys = self.oracle_list()
        mine = (fd.export_time // self.knobs["export_period"] + t) % len(keys) == self.my_idx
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
        # base_height: keep it while B is on the best chain, deep enough, fresh enough, and nothing above it is a snapshot
        if pt.base is not None and not (pt.base <= pub.tip and self.chain.id_at(pt.base) == pt.bid
                                        and pub.tip - pt.base >= self.knobs["base_depth"]
                                        and pub.tip - pt.base < self.params.SNAP_AGE_BLOCKS
                                        and not self.chain.flagged_above(pt.base)):
            pt.base = None
        if pt.base is None:
            b = C.pick_base(self.params, pub.tip, self.chain.newest_flag(), self.knobs)
            if b is None:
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
            self._propose(pt, built, None, None)
        else:
            frm, uids = answered
            changed = core != pt.last_core
            self._propose(pt, built, uids, None if changed else [frm])

    def _propose(self, pt, built, uids, only):
        core = built.core
        pt.last_core = core
        pt.proposed.add(core)
        sig = crypto.sign(self.sk, self.params.CHAIN_ID + core, self.params.CTX_SNAP)
        self.add_sig(core, self.my_idx, sig)
        out = {}
        for r in built.recs_by_uid.values():
            out[r.raw] = r
        if uids:
            ws = set(uids)
            for r in self._records_of(pt.fixed, pt.answers.values()):
                if r.uid in ws:
                    out[r.raw] = r
        msg = {"export_time": pt.E, "t": pt.t, "core": core.hex(), "sig": sig.hex(),
               "b_hash": pt.bid.hex(), "records": [r.wire() for r in out.values()]}
        to = self.send_all("/oracle/proposal", msg, only)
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
        for r in self._recs_in(body, frm):
            if r is not None:
                pt.answers[r.raw] = r
        self.proposer_tick(self.clock.now(), False, answered=(frm, uids))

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

    def _send(self, code, obj):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path.split("?")[0] == "/status":
            return self._send(200, FET.status())
        self._send(404, {"error": "no route"})

    def do_POST(self):
        path = self.path.split("?")[0]
        try:
            n = wire.content_length(self.headers.get("Content-Length"),
                                    wire.body_limit(path, self.headers.get("X-Goose-From"), FET.peers))
        except Exception:
            self.close_connection = True
            return self._send(413, {"error": "body missing its length or too large"})
        raw = self.read_body(n)
        try:
            obj = json.loads(raw or b"{}")
        except Exception:
            return self._send(400, {"error": "bad json"})
        if path == "/submit":
            try:
                kind, raw = obj["type"], bytes.fromhex(obj["hex"])
            except Exception:
                return self._send(400, {"error": "bad body"})
            sender = sender_of(wire.client_address(FET.conf, self.headers.get, self.client_address[0]))
            res, why = FET.store.submit(kind, raw, sender, wait=3.0)
            return self._send(200, {"result": res, "reason": why})
        if path in wire.ORACLE_ROUTES:
            # PROTOCOL.md 3a: the sender is the oracle whose key signed the message, never a bare header
            try:
                _, keys = FET.oracle_list()
                frm = wire.verified_sender(FET.params, keys, FET.pos, path, obj,
                                           self.headers.get("X-Goose-From"), self.headers.get("X-Goose-Wire"))
            except Exception:
                frm = None
            if frm is None or frm not in FET.peers:
                return self._send(403, {"error": "not signed by an oracle of the list"})
            FET.put(path[len("/oracle/"):], obj, frm)
            return self._send(200, {"queued": True})
        self._send(404, {"error": "no route"})
