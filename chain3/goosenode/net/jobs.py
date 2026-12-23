"""The one thread that owns the Core, and its queues.

Every call that changes the Core or reads its store is a job of one of four classes. Each class
has its own bounded queue; a full queue refuses at once (`Busy`, answered 503 `busy`).

How the thread picks, so that no class starves another and a flood in one leaves the others
served: the classes have an order, CONTROL, BLOCKS, ENTRIES, READS. The thread takes the first
job of the first class that has one, except that every other job may be a turn out of this order:
the classes whose first job has waited STARVE_SECONDS take these turns round, the first waiting
class among them. So whatever arrives and whenever, a job with none before it in its class and no
higher class waiting has the running job and at most one more before it, and one that has waited
STARVE_SECONDS the running job and at most seven more. Floods inside a class are bounded by the
queue and by the rate limits of the server, not by this order.

The thread also calls `tick` once a second (the core's `tick(now)`), and `refresh` after jobs
that may have changed what the tip-only answers need."""
import collections
import logging
import threading

log = logging.getLogger("goosenode.net")

CONTROL, BLOCKS, ENTRIES, READS = "control", "blocks", "entries", "reads"
ORDER = (CONTROL, BLOCKS, ENTRIES, READS)


class Busy(Exception):
    """The queue of the class is full, or the node is stopping."""


class JobTimeout(Exception):
    """The caller stopped waiting; the job is cancelled if it has not started."""


class Job:
    __slots__ = ("fn", "cls", "done", "result", "exc", "cancelled", "t0", "started")

    def __init__(self, fn, cls, t0):
        self.fn, self.cls, self.t0 = fn, cls, t0
        self.done = threading.Event()
        self.result = self.exc = None
        self.cancelled = False
        self.started = False


class Jobs:
    def __init__(self, core, limits, clock, *, on_tick=None, on_refresh=None, on_fault=None, tick_every=1.0):
        self.core, self.lim, self.clock = core, limits, clock
        self.on_tick, self.on_refresh, self.on_fault = on_tick, on_refresh, on_fault
        self.tick_every = tick_every
        self._caps = {CONTROL: limits.QUEUE_CONTROL, BLOCKS: limits.QUEUE_BLOCKS,
                      ENTRIES: limits.QUEUE_ENTRIES, READS: limits.QUEUE_READS}
        self._q = {c: collections.deque() for c in ORDER}
        self._cv = threading.Condition()
        self._stop = False
        self._in_order_next = False    # the last job had a turn out of order: the next one is taken in order
        self._last_turn = 0            # the place in ORDER of the class with the last turn out of order
        self._dirty = False
        self._last_tick = clock.mono() - tick_every
        self._last_refresh = 0.0
        self.order_log = None          # tests: a list that gets the class of every job run
        self.thread = threading.Thread(target=self._run, name="core-thread", daemon=True)
        self.ran = 0

    def start(self):
        self.thread.start()

    # ------------------------------------------------------------ callers
    def submit(self, cls, fn):
        job = Job(fn, cls, self.clock.mono())
        with self._cv:
            if self._stop:
                raise Busy("stopping")
            q = self._q[cls]
            if len(q) >= self._caps[cls]:
                raise Busy(cls)
            q.append(job)
            self._cv.notify()
        return job

    def call(self, cls, fn, timeout):
        """Run `fn(core)` on the core thread and wait for its value. Raises Busy, JobTimeout,
        or whatever `fn` raised (the caller turns that into a 500 `fault`)."""
        job = self.submit(cls, fn)
        if not job.done.wait(timeout):
            job.cancelled = True
            raise JobTimeout(cls)
        if job.exc is not None:
            raise job.exc
        return job.result

    def depth(self):
        with self._cv:
            return {c: len(self._q[c]) for c in ORDER}

    def stop(self, wait=True):
        with self._cv:
            self._stop = True
            self._cv.notify_all()
        if wait and self.thread.is_alive() and threading.current_thread() is not self.thread:
            self.thread.join(60)

    # ------------------------------------------------------------ the thread
    def _pick(self, now):
        """With the lock held. The first job of the first class that has one, except that every
        other job may be one of any class whose first job has waited STARVE_SECONDS."""
        for q in self._q.values():                 # a job nobody waits for any more uses no turn
            while q and q[0].cancelled:
                q.popleft()
        first = next((i for i, c in enumerate(ORDER) if self._q[c]), None)
        if first is None:
            return None
        if not self._in_order_next:
            # these turns go round: READS, ENTRIES, BLOCKS, CONTROL, then READS again. The first waiting
            # class has its place too: a higher one may be back when the next job is taken in order
            for k in range(1, 5):
                i = (self._last_turn - k) % 4
                q = self._q[ORDER[i]]
                if q and now - q[0].t0 >= self.lim.STARVE_SECONDS:
                    self._in_order_next, self._last_turn = True, i
                    return q.popleft()
        self._in_order_next = False
        return self._q[ORDER[first]].popleft()

    def _run(self):
        while True:
            with self._cv:
                while True:
                    if self._stop:
                        # finish what is queued as cancelled so no caller waits for ever
                        for c in ORDER:
                            for j in self._q[c]:
                                j.exc = Busy("stopping")
                                j.done.set()
                            self._q[c].clear()
                        return
                    now = self.clock.mono()
                    job = self._pick(now)
                    if job is not None or now - self._last_tick >= self.tick_every:
                        break
                    self._cv.wait(max(0.01, self._last_tick + self.tick_every - now))
            if job is not None:
                self._execute(job)
            now = self.clock.mono()
            if now - self._last_tick >= self.tick_every:
                self._last_tick = now
                self._tick()
            if self._dirty and now - self._last_refresh >= 0.25:
                self._refresh()

    def _execute(self, job):
        if job.cancelled:
            return
        job.started = True
        if self.order_log is not None:
            self.order_log.append(job.cls)
        try:
            job.result = job.fn(self.core)
        except BaseException as e:      # the caller decides; NodeFault stops the node
            job.exc = e
            if self.on_fault is not None:
                try:
                    self.on_fault(e)
                except Exception:
                    log.exception("fault handler failed")
        self.ran += 1
        if job.cls != READS:
            self._dirty = True
        job.done.set()

    def _tick(self):
        if self.on_tick is not None:
            try:
                self.on_tick(self.core, self.clock.now())
            except BaseException as e:
                if self.on_fault is not None:
                    self.on_fault(e)
                else:
                    log.exception("tick failed")
        self._refresh()

    def _refresh(self):
        self._dirty = False
        self._last_refresh = self.clock.mono()
        if self.on_refresh is not None:
            try:
                self.on_refresh(self.core, self.clock.now())
            except BaseException as e:
                if self.on_fault is not None:
                    self.on_fault(e)
                else:
                    log.exception("refresh failed")
