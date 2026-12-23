"""The core thread: one thread, classes that do not starve each other, answers that do not wait."""
import itertools
import threading
import time

import pytest

from goosenode.net import jobs as J
from goosenode.net.clock import Clock, FakeClock
from goosenode.net.limits import NetLimits

from fakecore import FakeCore
from harness import call, start


def test_every_core_call_runs_on_the_one_core_thread():
    core = FakeCore()
    n = start(core=core)
    try:
        for path in ("/p2p/headers?from=0&count=3", "/p2p/blocks?from=0&bytes=100", "/api/block?height=0"):
            call(n.port, "GET", path, source="127.0.0.%d" % (2 + hash(path) % 50))
        call(n.port, "POST", "/p2p/tx", {"tx": "00"})
        call(n.port, "POST", "/p2p/block", {"block": "00" * 300})
        call(n.port, "POST", "/p2p/locate", {"ids": ["00" * 32]})
        assert core.threads == {"core-thread"}, core.threads
    finally:
        n.stop()


def test_a_block_waits_for_one_job_however_many_reads_and_entries_are_queued():
    core = FakeCore()
    lim = NetLimits()
    ran = []
    jobs = J.Jobs(core, lim, Clock(), tick_every=3600)
    jobs.order_log = ran
    gate = threading.Event()
    jobs.start()
    jobs.submit(J.READS, lambda c: gate.wait(5))      # the job that is running
    time.sleep(0.1)
    busy = 0
    for i in range(10_000):                                   # 10,000 offered: the queues are full at their bounds
        cls = J.READS if i % 2 else J.ENTRIES
        try:
            jobs.submit(cls, lambda c: None)
        except J.Busy:
            busy += 1
    assert busy > 10_000 - lim.QUEUE_READS - lim.QUEUE_ENTRIES - 5
    blk = jobs.submit(J.BLOCKS, lambda c: None)
    ctl = jobs.submit(J.CONTROL, lambda c: None)
    gate.set()
    assert blk.done.wait(5) and ctl.done.wait(5)
    # the running job, then control, then the block: nothing of the 2,048 queued ones before it
    assert ran[:3] == [J.READS, J.CONTROL, J.BLOCKS], ran[:5]
    jobs.stop()


def test_a_full_queue_answers_busy_at_once():
    core = FakeCore()
    lim = NetLimits(QUEUE_ENTRIES=3)
    jobs = J.Jobs(core, lim, Clock(), tick_every=3600)       # not started: nothing is taken
    for _ in range(3):
        jobs.submit(J.ENTRIES, lambda c: None)
    t0 = time.monotonic()
    with pytest.raises(J.Busy):
        jobs.submit(J.ENTRIES, lambda c: None)
    assert time.monotonic() - t0 < 0.05
    jobs.submit(J.BLOCKS, lambda c: None)                    # another class is not affected


def test_full_queue_is_503_busy_over_http():
    core = FakeCore()
    core.delay["offer_tx"] = 0.4
    n = start(core=core, limits=NetLimits(QUEUE_ENTRIES=2, RATE_POST=1000.0, WORKERS=16))
    try:
        res = []

        def post(i):
            res.append(call(n.port, "POST", "/p2p/tx", {"tx": "00"}, source="127.0.0.%d" % (2 + i))[0])

        ts = [threading.Thread(target=post, args=(i,)) for i in range(10)]
        [t.start() for t in ts]
        [t.join(10) for t in ts]
        assert res.count(503) >= 5 and res.count(200) >= 2, res
    finally:
        n.stop()


def test_a_lower_class_that_has_waited_long_gets_a_turn():
    core = FakeCore()
    clk = FakeClock()
    lim = NetLimits(STARVE_SECONDS=2.0)
    ran = []
    jobs = J.Jobs(core, lim, clk, tick_every=3600)
    jobs.order_log = ran
    jobs.submit(J.READS, lambda c: None)
    clk.advance(3)
    for _ in range(3):
        jobs.submit(J.BLOCKS, lambda c: None)
    jobs.start()
    deadline = time.monotonic() + 3
    while len(ran) < 4 and time.monotonic() < deadline:
        time.sleep(0.01)
    assert ran[0] == J.READS and ran[1:] == [J.BLOCKS] * 3
    jobs.stop()


def queues(starve):
    """Jobs that are only picked, by `_pick`. With 0 every waiting job counts as one that has waited long."""
    return J.Jobs(FakeCore(), NetLimits(STARVE_SECONDS=starve), FakeClock(), tick_every=3600)


def picked(jobs):
    out = []
    while (job := jobs._pick(jobs.clock.mono())) is not None:
        out.append(job.cls)
    return out


def test_after_one_waiting_read_the_higher_classes_go_first_again():
    # the same order as after_one_waiting_read_the_higher_classes_go_first_again in node/ (net/jobs.rs)
    jobs = queues(0.0)
    for cls in [J.READS] * 6 + [J.ENTRIES, J.ENTRIES, J.BLOCKS, J.BLOCKS, J.CONTROL]:
        jobs.submit(cls, None)
    assert picked(jobs) == [J.READS, J.CONTROL, J.ENTRIES, J.BLOCKS, J.BLOCKS, J.ENTRIES, J.READS, J.READS,
                            J.READS, J.READS, J.READS]


def test_a_job_nobody_waits_for_uses_no_turn():
    jobs = queues(0.0)
    for _ in range(4):
        jobs.submit(J.READS, None)
    for _ in range(5):
        jobs.submit(J.BLOCKS, None).cancelled = True
    jobs.submit(J.BLOCKS, None)
    assert picked(jobs) == [J.READS, J.BLOCKS, J.READS, J.READS, J.READS]


@pytest.mark.parametrize("flooded", [[c for i, c in enumerate(J.ORDER) if mask >> i & 1] for mask in range(1, 16)],
                         ids="+".join)
def test_the_longest_wait_of_each_class_is_a_few_jobs_whatever_is_flooded(flooded):
    """The first of the flooded classes gets every other job at least, a lower one gets one in two jobs for
    every flooded class."""
    jobs = queues(0.0)
    for c in flooded * 2:
        jobs.submit(c, None)
    last, longest = dict.fromkeys(flooded, 0), dict.fromkeys(flooded, 0)
    for n in range(1, 601):
        c = jobs._pick(jobs.clock.mono()).cls
        jobs.submit(c, None)                                 # the flood goes on
        longest[c], last[c] = max(longest[c], n - last[c]), n
    for i, c in enumerate(flooded):
        most = 1 if len(flooded) == 1 else 2 if i == 0 else 2 * len(flooded)
        wait = max(longest[c], 600 - last[c])
        assert wait <= most, (flooded, c, wait, most)


@pytest.mark.parametrize("higher", [J.CONTROL, J.BLOCKS])
def test_a_payment_has_its_turn_while_jobs_of_a_higher_class_come_one_after_the_other(higher):
    # the same as a_payment_has_its_turn_while_jobs_of_a_higher_class_come_one_after_the_other in node/ (net/jobs.rs)
    jobs = queues(0.0)
    for _ in range(50):
        jobs.submit(J.READS, None)
    jobs.submit(J.ENTRIES, None)
    order = []
    while J.ENTRIES not in order and len(order) < 50:
        order.append(jobs._pick(jobs.clock.mono()).cls)
        # its caller sends the next one once it has the answer: while the job after it runs
        if order[-1] != higher and not jobs.depth()[higher]:
            jobs.submit(higher, None)
    assert len(order) <= 8, order


@pytest.mark.parametrize("higher_come", [True, False])
@pytest.mark.parametrize("cls", J.ORDER)
def test_the_longest_wait_holds_whatever_arrives_between_two_jobs(cls, higher_come):
    """The limits in the head of jobs.py, for every way the other classes can come and go between two
    picks: each of them has no job, a new one, or one that has waited long."""
    place = J.ORDER.index(cls)
    others = [c for i, c in enumerate(J.ORDER) if i > place or (i < place and higher_come)]
    states = list(itertools.product((False, True), range(4)))
    longest = dict.fromkeys(states, 0)                       # until the one of `cls` is taken, from every state
    for _ in range(20):
        new = dict(longest)
        for state, ages in itertools.product(states, itertools.product((None, 0, 3), repeat=len(others))):
            jobs = queues(2.0)
            for c, age in [(cls, 3), *zip(others, ages)]:
                if age is not None:
                    jobs.submit(c, None).t0 -= age
            jobs._in_order_next, jobs._last_turn = state
            taken = jobs._pick(jobs.clock.mono()).cls
            more = 0 if taken == cls else longest[jobs._in_order_next, jobs._last_turn]
            new[state] = max(new[state], 1 + more)
        longest = new
    assert max(longest.values()) <= (8 if place and higher_come else 2)


def test_blocks_payments_and_control_jobs_are_served_while_more_reads_wait_than_it_can_answer():
    jobs = J.Jobs(FakeCore(), NetLimits(STARVE_SECONDS=0.05), Clock())
    jobs.start()
    done = threading.Event()

    def ask(cls):
        while not done.is_set():
            jobs.call(cls, lambda c: time.sleep(0.005), 30)

    # 40 callers of 5 ms reads
    ts = [threading.Thread(target=ask, args=(J.READS,), daemon=True) for _ in range(40)]
    try:
        [t.start() for t in ts]
        time.sleep(0.6)
        for cls in (J.CONTROL, J.BLOCKS, J.ENTRIES):
            assert jobs.call(cls, lambda c: cls, 5) == cls
        # one caller of blocks, one after the other, on top: each payment has its turn after a few jobs
        ts.append(threading.Thread(target=ask, args=(J.BLOCKS,), daemon=True))
        ts[-1].start()
        time.sleep(0.3)
        before = []
        for _ in range(5):
            n = jobs.ran
            before.append(jobs.call(J.ENTRIES, lambda c: jobs.ran - n, 30))
        # up to 10 in the 50 ms until its turn comes, the running one and seven more
        assert max(before) <= 30, before
    finally:
        done.set()
        [t.join(30) for t in ts]
        jobs.stop()


def test_answers_that_need_only_the_tip_do_not_wait_for_a_slow_block_check():
    core = FakeCore()
    core.delay["offer_block"] = 1.5                 # a block check that takes (a scaled) 8 seconds
    n = start(core=core)
    try:
        t = threading.Thread(target=lambda: call(n.port, "POST", "/p2p/block", {"block": "00" * 300},
                                                 source="127.0.0.5"), daemon=True)
        t.start()
        time.sleep(0.3)
        assert ("offer_block", "core-thread") in core.calls
        t0 = time.monotonic()
        a = "00" * 32
        for path in ("/p2p/info", "/api/status", f"/api/account?addr={a}", f"/api/quote?from={a}&amount=5&fee=1"):
            st, hd, body = call(n.port, "GET", path, source="127.0.0.6")
            assert st == 200, (path, body)
        assert time.monotonic() - t0 < 0.5
        # a read of the store, in contrast, waits behind the running job
        t1 = time.monotonic()
        st, hd, body = call(n.port, "GET", "/p2p/headers?from=0&count=1", source="127.0.0.7")
        assert st == 200 and time.monotonic() - t1 > 0.5
        t.join(5)
    finally:
        n.stop()


def test_a_nodefault_in_a_job_stops_the_node_and_other_errors_do_not():
    from goose3.errors import NodeFault
    core = FakeCore()
    n = start(core=core)
    try:
        def bug(c):
            raise KeyError("a bug")
        with pytest.raises(KeyError):
            n.jobs.call(J.READS, bug, 5)
        assert not n.stop_event.is_set()
        assert call(n.port, "GET", "/p2p/info")[0] == 200
        def bad_disk(c):
            raise NodeFault("disk full")
        with pytest.raises(NodeFault):
            n.jobs.call(J.READS, bad_disk, 5)
        assert n.stop_event.is_set() and n.fault is not None
    finally:
        n.stop()
