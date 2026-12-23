"""Saving and loading the held records (08 section 10.3): a failed save is tried again, the file is on the disk
before it replaces the old one, and one damaged entry does not cost the others or stop the start."""
import asyncio
import json
import os
import sys
import threading
import time
import types

import pytest

from goose3.chain import Wallet
from goose3.records import sign_keep

from fetchers.tests.helpers import PARAMS, PKS, conf

OWNER = Wallet.from_int(5001)
UIDS = (7, 8)


def keep_hex(uid, made=40):
    return sign_keep(PARAMS, uid, OWNER.addr, made, OWNER.pk, OWNER.sk).encode().hex()


class A:
    @staticmethod
    def open(path):
        from fetchers.a.store import Store
        return Store(types.SimpleNamespace(params=PARAMS), path)

    @staticmethod
    def hold(st, uid):
        from fetchers.a import recs
        st.keep[uid] = recs.parse("keep", bytes.fromhex(keep_hex(uid)))
        st.dirty = True

    @staticmethod
    def keeps(st):
        return set(st.keep)

    @staticmethod
    def file(entries):
        return {"keeps": entries}


class B:
    @staticmethod
    def open(path):
        from fetchers.b.store import Store
        st = Store(types.SimpleNamespace(knobs={"per_sender_queue": 4}, lk=threading.RLock(), params=PARAMS), path)
        st.load()
        return st

    @staticmethod
    def hold(st, uid):
        from fetchers.b import build
        st.keep[uid] = build.decode("keep", bytes.fromhex(keep_hex(uid)))
        st.dirty = True

    @staticmethod
    def keeps(st):
        return set(st.keep)

    @staticmethod
    def file(entries):
        return {"keeps": entries, "passed": ["zz", "00" * 32, 5]}


class C:
    @staticmethod
    def open(path):
        from fetchers.c.store import Store
        st = Store(types.SimpleNamespace(conf={"data_dir": os.path.dirname(path)}, params=PARAMS))
        st.load()
        return st

    @staticmethod
    def hold(st, uid):
        from fetchers.c.recs import get_rec
        st.held["keep"][uid] = get_rec("keep", bytes.fromhex(keep_hex(uid)))
        st.dirty = True

    @staticmethod
    def keeps(st):
        return set(st.held["keep"])

    @staticmethod
    def file(entries):
        return [{"state": "held", "type": "keep", "hex": h} for h in entries if isinstance(h, str)] + [
            {"type": "keep", "hex": keep_hex(UIDS[0])}, {"state": "held", "type": "keep", "hex": "zz"},
            {"state": "held", "type": "keep"}, 5]


@pytest.fixture(params=[A, B, C], ids=["a", "b", "c"])
def fx(request, tmp_path):
    return request.param, str(tmp_path / "records.json")


def test_a_failed_save_is_tried_again(fx, monkeypatch):
    kind, path = fx
    st = kind.open(path)
    kind.hold(st, UIDS[0])
    with monkeypatch.context() as m:
        def full(src, dst):
            raise OSError("no space left")
        m.setattr(os, "replace", full)
        with pytest.raises(OSError):
            st.save()
    assert st.dirty
    st.save(**({"force": True} if kind is B else {}))        # B waits a second between tries; the loop does
    assert kind.keeps(kind.open(path)) == {UIDS[0]}


def test_the_file_is_on_the_disk_before_it_replaces_the_old_one(fx, monkeypatch):
    kind, path = fx
    st = kind.open(path)
    kind.hold(st, UIDS[0])
    calls, real_replace = [], os.replace

    def fsync(fd):
        with open(path + ".tmp") as f:
            json.load(f)                         # all of it is out of the program's own buffer
        calls.append("fsync")
    monkeypatch.setattr(os, "fsync", fsync)
    monkeypatch.setattr(os, "replace", lambda s, d: (calls.append("replace"), real_replace(s, d))[1])
    st.save()
    assert calls == ["fsync", "replace"]


def test_a_damaged_entry_is_skipped(fx):
    kind, path = fx
    with open(path, "w") as f:
        json.dump(kind.file(["zz", keep_hex(UIDS[0]), 5, "00", keep_hex(UIDS[1])]), f)
    assert kind.keeps(kind.open(path)) == set(UIDS)


def test_an_entry_with_one_changed_digit_is_skipped(fx):
    """It still decodes, but a held record with a bad signature would stop this oracle's own turns."""
    kind, path = fx
    bad = keep_hex(UIDS[0])
    bad = bad[:-200] + ("1" if bad[-200] == "0" else "0") + bad[-199:]
    with open(path, "w") as f:
        json.dump(kind.file([bad, keep_hex(UIDS[1])]), f)
    assert kind.keeps(kind.open(path)) == {UIDS[1]}


def test_b_remembers_at_most_100000_passed_hashes():
    from fetchers.b.store import Store
    passed_on = []
    st = Store(types.SimpleNamespace(knobs={"per_sender_queue": 4}, passon=passed_on.append), None)
    st.passed = {i.to_bytes(32, "big") for i in range(100000)}
    for i in range(100000, 100003):
        st._pass_on(types.SimpleNamespace(h=i.to_bytes(32, "big")))
    assert len(passed_on) == 3
    assert len(st.passed) <= 100000


# ------------------------------------------------------------------------------- the real loops

class Disk:
    """The records file cannot be replaced while `broken` is set; the event log fails too when `log_fails` is set
    (a full disk). `replaces` counts the tries, `log_lines` the lines that were written to the log."""
    def __init__(self, mp, owner, attr, error, log_fails):
        self.broken, self.error, self.replaces, self.log_lines = True, error, 0, []
        real_replace, real_log, disk = os.replace, getattr(owner, attr), self

        def replace(src, dst):
            disk.replaces += 1
            if disk.broken:
                raise disk.error
            real_replace(src, dst)

        class Log:
            def write(self, text):
                if disk.broken and log_fails:
                    raise OSError("no space left")
                disk.log_lines.append(text)
                return real_log.write(text)

            def __getattr__(self, name):
                return getattr(real_log, name)

        mp.setattr(os, "replace", replace)
        setattr(owner, attr, Log())


def wait_for(cond, seconds=8.0):
    """By the clock that is never set: the other one can jump on a test machine (WSL)."""
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if cond():
            return True
        time.sleep(0.02)
    return cond()


class Loop:
    """The real loop of fetcher A (run) or B (tick_loop) in a thread, with one record held and not yet saved."""
    def __init__(self, which, tmp_path, mp, error, log_fails):
        self.path, self.kind = str(tmp_path / "records.json"), (A if which == "a" else B)
        if which == "a":
            from fetchers.a.fetcher import Fetcher
            self.f = Fetcher(conf(tmp_path))
            self.f.next_fetch = float("inf")
            self.disk = Disk(mp, self.f.log, "f", error, log_fails)
            target, self.stop = self.f.run, self.f.stop.set
        else:
            from fetchers.b.oracle import Oracle
            self.f = Oracle(conf(tmp_path))
            self.disk = Disk(mp, self.f, "_ev", error, log_fails)
            target, self.stop = self.f.tick_loop, lambda: setattr(self.f, "stop", True)
        self.kind.hold(self.f.store, UIDS[0])
        self.thread = threading.Thread(target=target, daemon=True)
        self.thread.start()

    def saved(self):
        return os.path.exists(self.path) and self.kind.keeps(self.kind.open(self.path)) == {UIDS[0]}

    def bad_message(self):
        """A message the loop cannot handle: it is logged as an error and dropped."""
        if self.kind is A:
            self.f.put("no_such_kind", None, PKS[1])
        else:
            self.f.post_in("snapshot", None, PKS[1])

    def bad_message_logged(self):
        return any("no_such_kind" in line or "inbox:snapshot" in line for line in self.disk.log_lines)

    def finish(self):
        self.stop()
        self.thread.join(5)


class Said:
    """The lines on stderr about a failed save, so far."""
    def __init__(self, capsys):
        self.capsys, self.text = capsys, ""

    def count(self):
        self.text += self.capsys.readouterr().err
        return self.text.count("the held records could not be saved")


@pytest.mark.parametrize("which", ["a", "b"])
def test_a_full_disk_does_not_stop_the_loop_and_the_records_are_saved_later(which, tmp_path, monkeypatch, capsys):
    loop, said = Loop(which, tmp_path, monkeypatch, OSError("no space left"), log_fails=True), Said(capsys)
    try:
        assert wait_for(lambda: loop.disk.replaces >= 2 or not loop.thread.is_alive(), 4)
        assert loop.thread.is_alive()                # the log failed too, and the loop still goes on
        loop.bad_message()                           # any other event while the disk is full
        tries = loop.disk.replaces
        assert wait_for(lambda: loop.disk.replaces > tries + 1 or not loop.thread.is_alive(), 4)
        assert loop.thread.is_alive()
        assert not loop.saved()
        assert said.count() == 1                     # the log cannot say it, so stderr does, once
        loop.disk.broken = False                     # space is free again
        assert wait_for(loop.saved)
        loop.bad_message()
        assert wait_for(loop.bad_message_logged)     # and the log works again
        assert loop.thread.is_alive()
        assert wait_for(lambda: not loop.f._save_failed)
        loop.disk.broken, tries = True, loop.disk.replaces
        loop.f.store.dirty = True
        assert wait_for(lambda: loop.disk.replaces > tries + 1)
        assert said.count() == 2                     # a new run of failures is said again, once
    finally:
        loop.finish()


@pytest.mark.parametrize("which", ["a", "b"])
def test_a_save_that_keeps_failing_is_tried_once_a_second_and_logged_once(which, tmp_path, monkeypatch):
    loop = Loop(which, tmp_path, monkeypatch, PermissionError("not writable"), log_fails=False)
    try:
        assert wait_for(lambda: loop.disk.replaces >= 1)
        start, tries = time.monotonic(), loop.disk.replaces
        assert wait_for(lambda: loop.disk.replaces >= tries + 2)
        assert time.monotonic() - start > 0.9        # one try a second, not one for each tick
        assert loop.thread.is_alive()
        assert sum('"where": "save"' in line for line in loop.disk.log_lines) == 1
        loop.disk.broken = False
        assert wait_for(loop.saved)
    finally:
        loop.finish()


@pytest.mark.parametrize("which", ["a", "b"])
def test_a_clock_that_is_set_back_does_not_stop_the_saving(which, tmp_path, monkeypatch):
    loop, real = Loop(which, tmp_path, monkeypatch, OSError("no space left"), log_fails=True), time.time
    try:
        assert wait_for(lambda: loop.disk.replaces >= 1)
        monkeypatch.setattr(time, "time", lambda: real() - 3600)
        loop.disk.broken = False
        assert wait_for(loop.saved)
    finally:
        loop.finish()


def test_c_goes_on_with_a_full_disk_and_the_record_is_saved_later(tmp_path, monkeypatch, capsys):
    """The real run() of fetcher C: a record is handed in while neither the log nor the records file can be written."""
    from fetchers.c.core import Fetcher
    f, path, said = Fetcher(conf(tmp_path)), str(tmp_path / "records.json"), Said(capsys)
    disk = Disk(monkeypatch, f, "events", OSError("no space left"), log_fails=True)

    async def no_news():
        return False
    f.chain.synced, f.chain.sync = True, no_news
    f.oracle_set = lambda: (2, PKS)
    f.store.cheap, f.store.sweep = (lambda rec: None), (lambda: None)      # the test chain has no such user

    async def until(cond, task, seconds=8.0):
        end = time.monotonic() + seconds
        while time.monotonic() < end and not cond() and not task.done():
            await asyncio.sleep(0.02)
        return cond() and not task.done()

    async def go():
        task = asyncio.ensure_future(f.run())
        try:
            fut = f.store.submit("keep", bytes.fromhex(keep_hex(UIDS[0], f.chain.tip)), "1.1.1.1")
            assert await until(fut.done, task)
            assert fut.result()["result"] == "taken"
            assert await until(lambda: disk.replaces >= 2, task)
            assert not os.path.exists(path)
            assert said.count() == 1                 # nobody else is told: the log is on the same disk
            disk.broken = False                      # space is free again
            assert await until(lambda: os.path.exists(path), task)
            fut = f.store.submit("keep", bytes.fromhex(keep_hex(UIDS[1], f.chain.tip)), "1.1.1.1")
            assert await until(lambda: fut.done() and not f.store.dirty, task)
            assert len(disk.log_lines) == 1          # and the log works again
            disk.broken, tries = True, disk.replaces
            f.store.dirty = True
            assert await until(lambda: disk.replaces > tries + 1, task)
            assert said.count() == 2
        finally:
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)
    asyncio.run(go())
    assert C.keeps(C.open(path)) == set(UIDS)


def test_c_goes_on_when_stderr_is_on_the_full_disk_too(tmp_path, monkeypatch):
    from fetchers.c.core import Fetcher
    f, calls = Fetcher(conf(tmp_path)), {"sync": 0, "tick": 0, "cheap": 0}
    disk = Disk(monkeypatch, f, "events", OSError("no space left"), log_fails=True)
    f.chain.synced, f.oracle_set, f.store.sweep, f.store.dirty = True, (lambda: (2, PKS)), (lambda: None), True

    class Full:
        def write(self, text):
            raise OSError("no space left")

        def flush(self):
            pass

    def fails(name):
        calls[name] += 1
        raise ValueError(name)

    async def sync():
        fails("sync")
    f.chain.sync, f.tick = sync, lambda: fails("tick")

    async def go():
        task = asyncio.ensure_future(f.run())
        while not f.started:
            await asyncio.sleep(0.02)
        f.store.cheap = lambda rec: None         # let the record into the queue
        fut = f.store.submit("keep", bytes.fromhex(keep_hex(UIDS[0], f.chain.tip)), "1.1.1.1")
        f.store.cheap = lambda rec: fails("cheap")
        end = time.monotonic() + 8
        while time.monotonic() < end and not task.done() and not (
                calls["sync"] > 1 and calls["tick"] > 1 and disk.replaces > 1 and fut.done()):
            await asyncio.sleep(0.02)
        alive = not task.done()
        task.cancel()
        await asyncio.gather(task, return_exceptions=True)
        return alive, fut.done()

    with monkeypatch.context() as m:
        m.setattr(sys, "stderr", Full())
        assert asyncio.run(go()) == (True, True)
    assert calls["cheap"] == 1 and disk.replaces > 1


@pytest.mark.parametrize("kind", [A, B, C])
def test_a_failed_write_leaves_no_temp_file(kind, tmp_path, monkeypatch):
    path = str(tmp_path / "records.json")
    st = kind.open(path)
    kind.hold(st, UIDS[0])

    def full(f):
        raise OSError("no space left")
    monkeypatch.setattr(os, "fsync", full)
    with pytest.raises(OSError):
        st.save()
    assert not os.path.exists(path + ".tmp")
