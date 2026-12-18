"""Catching up and news (brief: "Peers and sync"; INTERFACE §2).

One coordinator thread and PEERS_OUT fetcher threads, a fixed number, never one for each peer or
request. A peer has at most one task at a time. Everything a peer says goes through the core's
offers: sync decides nothing about validity and trusts no `height`, `work` or `ready` a peer
states. They only decide whom to ask."""
import collections
import logging
import queue
import random
import threading
import time

from goose3 import codec

from . import client, wire
from .client import PeerError
from .jobs import BLOCKS, CONTROL, ENTRIES, READS, Busy, JobTimeout
from .server import esc
from .wire import Refused

log = logging.getLogger("goosenode.net")

HEADER_BATCH = 3000
LOCATE_ROUNDS = 4                  # rounds of locate inside one gap (each makes it ~64 times smaller)
BODY_RUN_BYTES = 4_000_000
INFO_MAX = 8192
LISTING_MAX = 6008 * 70 + 4096
HEADERS_ANSWER_MAX = HEADER_BATCH * 392 + 4096
BLOCKS_ANSWER_MAX = 2 * BODY_RUN_BYTES + 65536


class Skip(Exception):
    """The core was busy or too slow for this step; try later."""


class Sync:
    def __init__(self, node):
        self.node, self.lim, self.clock = node, node.lim, node.clock
        self.tasks = queue.Queue()
        self.wake_ev = threading.Event()
        self._stop = False
        self._alarms = {}
        self._warned = set()
        self.main = threading.Thread(target=self._coordinator, name="sync-main", daemon=True)
        self.fetchers = [threading.Thread(target=self._fetcher, name=f"sync-{i}", daemon=True)
                         for i in range(self.lim.PEERS_OUT)]
        self.rng = random.Random()
        self._pushed = {}
        self._pace_state = {}
        self._pace_lock = threading.Lock()

    def start(self):
        self.main.start()
        for t in self.fetchers:
            t.start()

    def stop(self):
        self._stop = True
        self.wake_ev.set()
        for _ in self.fetchers:
            self.tasks.put(None)
        self.main.join(5)
        for t in self.fetchers:
            t.join(5)

    def wake(self):
        self.wake_ev.set()

    def alarm_words(self):
        return list(self._alarms)

    # ------------------------------------------------------------ the coordinator
    def _coordinator(self):
        peers = self.node.peers
        while not self._stop:
            self.wake_ev.wait(0.5)
            self.wake_ev.clear()
            if self._stop:
                return
            try:
                mono = self.clock.mono()
                for p in peers.due(mono):
                    p.busy = True
                    self.tasks.put(("poll", p))
                for p in peers.active_peers():
                    if p.news and not p.busy and p.connected:
                        p.busy = True
                        self.tasks.put(("push", p))
            except Exception:
                log.exception("sync coordinator")

    def _fetcher(self):
        peers = self.node.peers
        while True:
            item = self.tasks.get()
            if item is None or self._stop:
                return
            kind, p = item
            log.debug("task %s %s", kind, esc(p.url))
            try:
                if kind == "poll":
                    self._poll(p)
                else:
                    self._push(p)
            except PeerError as e:
                self._failed(p, e)
            except Skip:
                peers.schedule(p, self.clock.mono())
            except Exception:
                log.exception("sync task failed")
                peers.fail(p)
                peers.backoff(p, self.clock.mono())
            finally:
                p.busy = False
                self.wake_ev.set()

    def _pace(self, p, post):
        """Stay under the rate limit the peer applies to us (INTERFACE §6): a bucket of the same
        size and speed, read and post apart."""
        rate = self.lim.RATE_POST if post else self.lim.RATE_READ
        cap = rate * self.lim.BURST_FACTOR
        key = (p.url, post)
        while True:
            now = time.monotonic()
            with self._pace_lock:
                tokens, last = self._pace_state.get(key, (cap, now))
                tokens = min(cap, tokens + (now - last) * rate)
                if tokens >= 1.0:
                    self._pace_state[key] = (tokens - 1.0, now)
                    return
                self._pace_state[key] = (tokens, now)
                wait = (1.0 - tokens) / rate
            time.sleep(min(wait, 1.0))

    # ------------------------------------------------------------ outcomes
    POINTS = {"too_large": 50, "bad_answer": 50, "redirect": 50, "private": 100, "timeout": 10, "status": 0,
              "connect": 0, "busy": 0}

    def _failed(self, p, e):
        peers = self.node.peers
        log.info("peer %s: %s", esc(p.url), esc(e))
        if e.kind == "busy":              # 429 or 503: the peer is busy, not wrong
            peers.schedule(p, self.clock.mono())
            return
        dropped = peers.fail(p, self.POINTS.get(e.kind, 0))
        peers.backoff(p, self.clock.mono())
        if dropped:
            self._gone(p)

    def _gone(self, p):
        if p.connected:
            p.connected = False
            try:
                self._job(CONTROL, lambda core: core.peer_gone(p.url))
            except Skip:
                pass

    def _penalise(self, p, points):
        if points and self.node.peers.penalise(p, points):
            self._gone(p)

    # ------------------------------------------------------------ talking
    def _job(self, cls, fn):
        try:
            return self.node.jobs.call(cls, fn, 30)
        except (Busy, JobTimeout):
            raise Skip() from None

    def _call(self, p, method, target, obj, max_bytes, ok404=False):
        self._pace(p, method == "POST")
        status, out, ip = client.fetch(p.scheme, p.host, p.port, method, target, obj, max_bytes=max_bytes,
                                       public_only=p.public_only(self.node.allow_private), limits=self.lim)
        p.ip = ip
        if status == 404 and ok404:
            return None
        if status in (429, 503):
            raise PeerError("busy", f"answer {status}")
        if status != 200:
            raise PeerError("status", f"answer {status}")
        return out

    # ------------------------------------------------------------ a poll
    def _poll(self, p):
        node, peers = self.node, self.node.peers
        core = node.core
        info = self._call(p, "GET", "/p2p/info", None, INFO_MAX)
        try:
            proto = info.get("proto")
            chain = wire.hexbytes(info.get("chain_id"), "chain_id", exact=32)
            if not isinstance(proto, int) or isinstance(proto, bool):
                raise wire.bad("proto")
            height = wire.decimal(info.get("height"), "height", 20)
            work = wire.decimal(info.get("work"), "work", 90)
            tip_id = wire.hexbytes(info.get("tip"), "tip", exact=32)
            their_time = wire.decimal(info.get("time"), "time", 20)
            versions = wire.hexbytes(info.get("versions"), "versions", exact=32)
        except Refused:
            raise PeerError("bad_answer", "info") from None
        if chain != node.params.CHAIN_ID:
            log.warning("peer %s is on another chain and is not asked again", esc(p.url))
            self._alarms["other_chain"] = True
            peers.mark_other_chain(p)
            self._gone(p)
            return
        if proto != 1:
            raise PeerError("status", "a protocol this node does not speak")
        if versions != node.versions and p.url not in self._warned:
            self._warned.add(p.url)
            log.warning("peer %s has another version schedule", esc(p.url))
            self._alarms["versions_differ"] = True
        peers.ok(p, p.ip)
        node.heard()
        p.info = {"height": str(height), "work": str(work), "tip": tip_id.hex()}
        now = self.clock.now()
        if not p.connected:
            self._job(CONTROL, lambda c: c.peer_connected(p.url, True, now))
            p.connected = True
        self._job(CONTROL, lambda c: c.peer_clock(p.url, their_time, self.clock.now()))
        # 07 §2: the node leaves its chain only for one with more work; on equal work it keeps its own. So a peer
        # whose other tip has the same work is neither followed nor pushed to: nothing of it would be taken.
        tip = core.tip
        if work > tip.work:
            self._catch_up(p)
        else:
            p.empty = 0
            if work < tip.work:
                self._push_behind(p)
        self._bodies(p)
        self._waiting(p)
        if self.node.discovery and self.rng.random() < 0.25:
            self._learn(p)
        peers.schedule(p, self.clock.mono())

    def _learn(self, p):
        out = self._call(p, "GET", "/p2p/peers", None, 32 * 140 + 4096)
        lst = out.get("peers")
        if not isinstance(lst, list):
            raise PeerError("bad_answer", "peers")
        for u in lst[:self.lim.PEERS_ANSWER_MAX]:
            self.node.peers.learn(u) if isinstance(u, str) else None

    # ------------------------------------------------------------ catching up
    def _locate_ids(self, tip):
        """The ids of our own chain to give to `locate`: the tip, then steps back that double:
        1, 2, 4, ... and the first block (INTERFACE §2). Returns [(height, id)]."""
        g0 = self.node.params.GENESIS_HEIGHT
        hs, step, h = [tip.height], 1, tip.height
        while h - step > g0 and len(hs) < self.lim.LOCATE_IDS_MAX - 1:
            h -= step
            hs.append(h)
            step *= 2
        if hs[-1] != g0:
            hs.append(g0)
        got = self._job(READS, lambda c: [c.id_at(x) for x in hs])
        out = []
        for x, i in zip(hs, got):
            if i is not None:
                out.append((x, bytes(i)))
        return out

    def _locate(self, p):
        """Ask the peer where our chain and its chain part. Returns the height after the answer.

        The answer is the highest offered block the peer holds, so the part lies between it and the
        next offered block above. After a fork more than a page deep that gap is wider than a page and
        the first page would be blocks both hold: offer blocks spread through the gap until it fits
        (as the Rust node; found by SidGrip, community PR #74)."""
        lh, _, _ = self._locate_gap(p, HEADER_BATCH)
        return lh + 1

    def _locate_gap(self, p, max_gap):
        pairs = self._locate_ids(self.node.core.tip)
        lh, lid = self._ask_locate(p, pairs)
        above = [h for h, _ in pairs if h > lh]
        hi = min(above) if above else None
        return self._refine_gap(p, lh, lid, hi, max_gap)

    def _refine_gap(self, p, lh, lid, hi, max_gap):
        for _ in range(LOCATE_ROUNDS):
            if hi is None or hi - lh <= max_gap:
                break
            pairs = self._gap_ids(lh, hi)
            if (lh, lid) not in pairs:
                raise Skip()                            # our own chain moved under us: abort and locate afresh next poll
            got_h, got_id = self._ask_locate(p, pairs)
            above = [h for h, _ in pairs if h > got_h]
            hi, lh, lid = (min(above) if above else hi), got_h, got_id
        if hi is not None and hi - lh > max_gap:
            raise Skip()
        cur = self._job(READS, lambda c: c.id_at(lh))
        if cur is None or bytes(cur) != lid:
            raise Skip()
        return lh, lid, hi

    def _gap_ids(self, lo, hi):
        """Blocks of our chain spread evenly between heights lo and hi (both left out), highest first,
        then lo itself, so that the answer is never below lo. Returns [(height, id)]."""
        k = max(1, self.lim.LOCATE_IDS_MAX - 1)
        step = max(1, -(-(hi - lo) // (k + 1)))
        hs = [h for h in (lo + i * step for i in range(k, 0, -1)) if h < hi] + [lo]
        got = self._job(READS, lambda c: [c.id_at(x) for x in hs])
        return [(x, bytes(i)) for x, i in zip(hs, got) if i is not None]

    def _ask_locate(self, p, pairs):
        out = self._call(p, "POST", "/p2p/locate", {"ids": [i.hex() for _, i in pairs]}, INFO_MAX)
        try:
            lid = wire.hexbytes(out.get("id"), "id", exact=32)
            lh = wire.decimal(out.get("height"), "height", 20)
        except Refused:
            raise PeerError("bad_answer", "locate") from None
        if (lh, lid) not in pairs:
            raise PeerError("bad_answer", "locate answers with a block that was not offered")
        return lh, lid

    def _catch_up(self, p):
        """INTERFACE §2, "Catching up". The headers from the height after the `locate` answer are
        offered as ONE sequence (at most 3,000 a call): 07 §2 takes a branch that forks off the
        node's chain only so, from the fork point, and only when the sequence has more work than
        the tip. One block of such a branch offered alone is `dropped` (no more work than the tip)
        and its child is `unknown_parent`, so news alone never moves the node onto it. Headers the
        node holds already (`known`: when `locate` answered a block below the fork) go in the same
        call and cost a lookup each."""
        deadline = self.clock.mono() + 40.0
        frm = self._locate(p)
        refetched = False
        backed = False
        while not self._stop and self.clock.mono() < deadline:
            out = self._call(p, "GET", f"/p2p/headers?from={frm}&count={HEADER_BATCH}", None, HEADERS_ANSWER_MAX)
            hs = out.get("headers")
            if not isinstance(hs, list) or len(hs) > HEADER_BATCH:
                raise PeerError("bad_answer", "headers")
            if not hs:
                # a peer that states more work than ours and has no headers to show for it: points, and
                # it is asked less often (not after a full page this call already took)
                if not backed:
                    p.empty += 1
                    self._penalise(p, 20)
                return
            try:
                hbs = [wire.hexbytes(x, "header", exact=194) for x in hs]
            except Refused:
                raise PeerError("bad_answer", "a header that is not hex") from None
            now = self.clock.now()
            res = self._job(BLOCKS, lambda c: c.offer_headers(p.url, hbs, now))
            self._after_peer(p, res, None, None)
            if res.status == "accepted":
                backed = True
                p.empty = 0
            elif res.status == "known":
                pending = self._job(
                    READS,
                    lambda c: any(
                        p.url in c.missing.get(codec.block_id(c.params, h), {}).get("from", ())
                        for h in hbs
                    ),
                )
                if not pending:
                    if not backed:
                        p.empty += 1
                    return
                backed = True
                p.empty = 0
            if res.status not in ("accepted", "known"):
                # `dropped`: what of the branch is in this batch has no more work than the tip. If the
                # batch was full and began with headers the node holds, the branch starts later: ask
                # once more from the first new header, so that the sequence is the branch's first 3,000.
                known = self._leading_known(res)
                if res.status == "dropped" and len(hbs) == HEADER_BATCH and known and not refetched:
                    refetched = True
                    frm += known
                    continue
                if not backed:
                    p.empty += 1
                return                                  # the core does not follow this sequence (now)
            self._bodies(p)
            frm += len(hbs)
            if len(hbs) < HEADER_BATCH:
                return

    @staticmethod
    def _leading_known(res):
        """How many headers at the start of an offer the core already held."""
        n = 0
        for it in getattr(res, "items", None) or ():
            if it.status != "known":
                break
            n += 1
        return n

    def _push_behind(self, p):
        """INTERFACE §2, "A peer that is behind": locate, post our headers from the height after
        the answer (at most 3,000 a call, in order: a branch the peer does not follow is so one
        sequence from the fork point, 07 §2), then the blocks whose bodies it lacks.

        `want` in the answer: the core fills it only when it refuses (`unknown_parent` names the
        parent it lacks), never for headers it took. Both cases are handled. Taken (`accepted` or
        `known`) with an empty `want`: the bodies of the headers just posted are sent in order,
        from the fork point, or from above the peer's stated tip when that tip is a block of our
        chain (it has those bodies). Taken with a `want`: the blocks named. `unknown_parent`: the
        peer's chain is not what `locate` said; nothing more now, the next round locates again.
        Anything else (`dropped`, `refused_deep`, ...): the peer does not follow this chain."""
        deadline = self.clock.mono() + 40.0
        lh, _, _ = self._locate_gap(p, 1)
        frm = lh + 1
        log.debug("peer %s is behind: sending headers from height %d", esc(p.url), frm)
        while not self._stop and self.clock.mono() < deadline:
            hbs = self._job(READS, lambda c: c.headers_from(frm, HEADER_BATCH))
            if not hbs:
                return
            out = self._call(p, "POST", "/p2p/headers", {"headers": [bytes(h).hex() for h in hbs]}, 2 * HEADER_BATCH * 70 + 4096)
            log.debug("headers to %s: %s %s want %s", esc(p.url), esc(out.get("status")), esc(out.get("code")),
                      len(out.get("want") or ()))
            want = out.get("want", [])
            if not isinstance(want, list) or len(want) > HEADER_BATCH:
                raise PeerError("bad_answer", "want")
            try:
                ids = [wire.hexbytes(w, "want", exact=32) for w in want]
            except Refused:
                raise PeerError("bad_answer", "want") from None
            if out.get("status") not in ("accepted", "known"):
                return
            if not ids:
                ids = self._bodies_to_push(p, frm, frm + len(hbs))
            for bid in ids:
                blk = self._job(READS, lambda c: c.block(bid))
                if blk is None:
                    continue
                o = self._call(p, "POST", "/p2p/block", {"block": bytes(blk).hex()}, 8192)
                log.debug("block to %s: %s", esc(p.url), esc(o.get("status")))
                if self._stop:
                    return
            frm += len(hbs)
            if len(hbs) < HEADER_BATCH:
                return

    def _bodies_to_push(self, p, lo, top):
        """The ids of our chain at heights lo .. top-1 whose bodies the peer may lack. The bodies
        up to the height it stated last are its own only if the tip it stated is a block of ours;
        if it is on another branch (two miners found a block at the same height), they start at
        the fork point `lo`."""
        info = p.info or {}
        try:
            their_h = int(info.get("height", ""))
            their_tip = bytes.fromhex(info.get("tip", ""))
        except (TypeError, ValueError):
            their_h, their_tip = None, None

        def job(c):
            start = lo
            if their_h is not None and their_h >= lo and bytes(c.id_at(their_h) or b"") == their_tip:
                start = min(their_h + 1, top)
            return [c.id_at(h) for h in range(start, top)]
        return [bytes(i) for i in self._job(READS, job) if i is not None]

    def _after_peer(self, p, res, kind, payload, relay=True):
        self._penalise(p, res.penalty)
        self.node.log_events(res.events)
        if relay and res.relay and kind in ("block", "tx", "snapshot"):
            self.node.peers.post_news(kind, payload, exclude_ip=p.ip, exclude=p)    # never back to where it came from

    # ------------------------------------------------------------ bodies
    def _bodies(self, p):
        """Ask this peer for the bodies the core wants from it (`wanted`, `asked`): a run with
        `blocks` when the peer's chain is the one wanted, else one by one."""
        node = self.node
        for _ in range(4):
            def job(c):
                mine = [bid for bid, who in c.wanted(self.clock.now()) if p.url in who]
                out = []
                for bid in mine[:128]:
                    hb = c.header(bid)
                    if hb is not None:
                        out.append((codec.decode_header(bytes(hb)).height, bytes(bid)))
                        c.asked(p.url, bid, self.clock.now())
                return sorted(out)
            want = self._job(BLOCKS, job)
            if not want:
                return
            wanted = {bid for _, bid in want}
            try:
                got = self._run(p, want[0][0], wanted)
                for _, bid in want:
                    if bid in got:
                        continue
                    out = self._call(p, "GET", f"/p2p/block?id={bid.hex()}", None,
                                     2 * (node.params.MAX_BODY_BYTES + 194) + 4096, ok404=True)
                    if out is not None:
                        self._offer_block(p, out.get("block"))
                    if self._stop:
                        return
            finally:
                self._asks_over(p, wanted)

    def _asks_over(self, p, ids):
        """07 §5: the asks of this round are over. A body that is still missing (the peer failed, timed out, answered
        404 or sent something else) is free to be asked of another peer at once, and of this one after its wait."""
        def job(c):
            now = self.clock.now()
            for bid in ids:
                c.ask_failed(p.url, bid, now)
        try:
            self._job(BLOCKS, job)
        except Skip:
            pass                                        # the asks then end with ASK_TIMEOUT

    def _run(self, p, h0, wanted):
        """Blocks in a run from `h0`. Returns the ids taken. A run whose first block is not one
        that was wanted is not the chain that was wanted: nothing is taken from it."""
        out = self._call(p, "GET", f"/p2p/blocks?from={h0}&bytes={BODY_RUN_BYTES}", None, BLOCKS_ANSWER_MAX,
                         ok404=True)
        if out is None:
            return set()
        lst = out.get("blocks")
        if not isinstance(lst, list) or len(lst) > 4096:
            raise PeerError("bad_answer", "blocks")
        got = set()
        last = None
        for x in lst:
            try:
                b = wire.hexbytes(x, "block", maxlen=self.node.params.MAX_BODY_BYTES + 194, minlen=194)
            except Refused:
                raise PeerError("bad_answer", "a block that is not hex") from None
            if self.node.params.H("block", b[:194]) not in wanted and not got:
                break
            bid, res = self._offer_block(p, b, relay=False, result=True)
            got.add(bid)
            last = (res, b)
        # catching up: of a run only its last block can be news, and only if it is our tip now (INTERFACE §2)
        if last is not None and last[0].relay:
            self.node.peers.post_news("block", last[1], exclude_ip=p.ip, exclude=p)
        return got

    def _offer_block(self, p, x, relay=True, result=False):
        try:
            b = x if isinstance(x, bytes) else wire.hexbytes(x, "block", maxlen=self.node.params.MAX_BODY_BYTES + 194,
                                                             minlen=194)
        except Refused:
            raise PeerError("bad_answer", "a block that is not hex") from None
        bid = self.node.params.H("block", b[:194])
        now = self.clock.now()
        res = self._job(BLOCKS, lambda c: c.offer_block(p.url, b, now))
        self._after_peer(p, res, "block", b, relay)
        if result:
            return bid, res
        return bid

    # ------------------------------------------------------------ the waiting list
    def _waiting(self, p):
        node = self.node
        out = self._call(p, "GET", "/p2p/waiting", None, LISTING_MAX)
        txs, snap = out.get("txs"), out.get("snapshot")
        if not isinstance(txs, list) or len(txs) > self.lim.WAITING_MAX:
            raise PeerError("bad_answer", "waiting")
        have = set(node.view.ids)
        missing = []
        for t in txs:
            try:
                tid = wire.hexbytes(t, "id", exact=32)
            except Refused:
                raise PeerError("bad_answer", "waiting") from None
            if tid not in have:
                missing.append(tid)
        # what we hold and the peer lacks is pushed to it, once for each peer (a node behind a router
        # cannot be asked; a list that came back after a reorganisation was never news)
        theirs = {bytes.fromhex(t) for t in txs}
        pushed = self._pushed.setdefault(p.url, collections.OrderedDict())
        for tid in node.view.ids:
            if len(pushed) > 8192:
                pushed.popitem(last=False)
            if tid in theirs or tid in pushed:
                continue
            pushed[tid] = True
            raw = node.waiting_tx(tid)
            if raw is not None:
                self._call(p, "POST", "/p2p/tx", {"tx": bytes(raw).hex()}, 8192)
            if len(pushed) % 64 == 0:
                break
        for tid in missing[:64]:
            o = self._call(p, "GET", f"/p2p/tx?id={tid.hex()}", None, 2 * self.lim.BODY_ENTRY, ok404=True)
            if o is None:
                continue
            try:
                raw = wire.hexbytes(o.get("tx"), "tx", maxlen=self.lim.BODY_ENTRY // 2)
            except Refused:
                raise PeerError("bad_answer", "tx") from None
            now = self.clock.now()
            res = self._job(ENTRIES, lambda c: c.offer_tx(p.url, raw, now))
            self._after_peer(p, res, "tx", raw)
        if snap is not None:
            try:
                sid = wire.hexbytes(snap, "snapshot", exact=32)
            except Refused:
                raise PeerError("bad_answer", "snapshot") from None
            if sid != node.view.snapshot:
                o = self._call(p, "GET", "/p2p/snapshot", None, 2 * self.lim.BODY_ENTRY, ok404=True)
                if o is not None and o.get("snapshot") is not None:
                    try:
                        raw = wire.hexbytes(o["snapshot"], "snapshot", maxlen=self.lim.BODY_ENTRY // 2)
                    except Refused:
                        raise PeerError("bad_answer", "snapshot") from None
                    now = self.clock.now()
                    res = self._job(ENTRIES, lambda c: c.offer_snapshot(p.url, raw, now))
                    self._after_peer(p, res, "snapshot", raw)

    # ------------------------------------------------------------ news
    def _push(self, p):
        peers = self.node.peers
        behind = False
        items = peers.take_news(p)
        log.debug("push task for %s with %d items", esc(p.url), len(items))
        for kind, payload in items:
            key = {"block": "block", "tx": "tx", "snapshot": "snapshot"}[kind]
            out = self._call(p, "POST", f"/p2p/{key}", {key: payload.hex()}, 8192)
            log.debug("pushed %s to %s: %s", kind, esc(p.url), esc(out.get("status")))
            if kind == "block" and out.get("status") == "unknown_parent":
                behind = True
        peers.ok(p, p.ip)
        if behind:
            self._push_behind(p)
