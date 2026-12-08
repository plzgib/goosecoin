"""SoloMining: a miner for one address, fed with templates of the core (brief, "SoloMining")."""
import logging
import struct

log = logging.getLogger("goosenode.mine")

REFRESH_SECONDS = 15          # new transactions and the clock (07 §3: time = max(clock, parent + 1))
KEEP_JOBS = 4


class SoloMining:
    def __init__(self, core, miner, address, ready=None):
        self.core, self.miner, self.address = core, miner, bytes(address)
        self._ready = ready or core.ready
        self.tip_id = None
        self.built = None                 # the clock of the last template
        self.jobs = {}                    # job id -> (header of 186, body)
        self.serial = 0
        self.idle = True
        self.found = 0
        self.last = None                  # the last answer of the core to a block of ours: (status, code)

    def tick(self, now):
        """Call often (every second or so) and at once when the tip changes. Returns the results
        the core gave to
        the blocks found since the last call."""
        core = self.core
        if not self._ready(now) or core.not_yet(now):      # 07 §2 and §5: no blocks while catching up or on an alarm,
                                                           # 07 §3: nor before the clock reaches the tip's time;
            dropped = [f for f in self.miner.poll() if f[3]]   # also none found on work handed out before (as the pool)
            if dropped:
                log.warning("%d block(s) found while the node is not ready: not offered", len(dropped))
            if not self.idle:
                self.miner.clear_job()
                self.idle = True
            self.tip_id = None
            return []
        out = self._offer_found(now)
        due = (self.idle or core.tip.id != self.tip_id or self.built is None
               or now - self.built >= REFRESH_SECONDS)
        if due:
            self._new_job(now)
        return out

    def _new_job(self, now):
        core = self.core
        tip_id = core.tip.id
        t = core.template(self.address, (), now)
        if t.code is not None:
            log.error("no template: %s", t.code)
            return
        self.serial += 1
        jid = self.serial
        self.jobs[jid] = (t[0], t[1])
        for k in [k for k in self.jobs if k <= jid - KEEP_JOBS]:
            del self.jobs[k]
        self.tip_id, self.built, self.idle = tip_id, now, False
        self.miner.set_job(jid, t[0] + bytes(8), int.from_bytes(t[0][50:82], "big"))

    def _offer_found(self, now):
        out = []
        for jid, nonce, _hash, is_block in self.miner.poll():
            if not is_block:
                continue
            job = self.jobs.get(jid)
            if job is None or job[0][10:42] != self.core.tip.id:      # built on a tip that is gone: worth nothing
                continue
            res = self.core.offer_block(None, job[0] + struct.pack("<Q", nonce) + job[1], now)
            self.found += 1
            self.last = (res.status, res.code)
            out.append(res)
            if res.status not in ("accepted", "known"):
                log.error("the core did not take our own block: %s %s", res.status, res.code)
        return out
