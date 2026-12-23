"""What a caller sends reaches events.jsonl and the program's error output only in short form, and events.jsonl
has a limit on its size with one older file behind it."""
import asyncio
import json
import os
import threading

import pytest

from goose3.codec import Snapshot

from fetchers import wire
from fetchers.tests.helpers import body, conf, raw_post

LIMIT = 16 * 1024 * 1024


class Running:
    """One fetcher made from a config, with its real front door on a free port."""

    def __init__(self, which, tmp):
        self.path = os.path.join(str(tmp), "events.jsonl")
        if which == "c":
            from fetchers.c.core import Fetcher
            from fetchers.c.net import Server
            loop = asyncio.new_event_loop()
            threading.Thread(target=loop.run_forever, daemon=True).start()

            async def start():
                f = Fetcher(conf(tmp))
                f.started = True                                             # as after run() has begun
                srv = Server(f.handle)
                await srv.start("127.0.0.1", 0)
                return f, srv.srv
            f, srv = asyncio.run_coroutine_threadsafe(start(), loop).result(20)
            self.log, self.port = f.ev, srv.sockets[0].getsockname()[1]

            def end():
                loop.call_soon_threadsafe(srv.close)
                loop.call_soon_threadsafe(loop.stop)
            self.end = end
            return
        if which == "a":
            from fetchers.a import fetcher as mod
            f = mod.FET = mod.Fetcher(conf(tmp))
            handler, self.log = mod.Handler, f.log.ev
        else:
            import fetchers.b.__main__ as mod
            f = mod.ORACLE = mod.Oracle(conf(tmp))
            handler, self.log = mod.H, f.log
        srv = wire.BoundedThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        self.port, self.end = srv.server_address[1], srv.shutdown

    def size(self):
        return os.path.getsize(self.path)

    def events(self):
        with open(self.path) as f:
            return [json.loads(line) for line in f]


@pytest.fixture(params=["a", "b", "c"])
def running(request, tmp_path):
    r = Running(request.param, tmp_path)
    r.which = request.param
    yield r
    r.end()


@pytest.mark.parametrize("kind", ["x" * 60000, ["x" * 60000], {"x" * 60000: 1}, "", None, 7],
                         ids=["text", "list", "object", "empty", "null", "number"])
def test_an_unknown_type_is_refused_and_logged_in_short_form(running, capsys, kind):
    st, answer = raw_post(running.port, "/submit", body({"type": kind, "hex": "00"}))
    assert running.size() < 1000
    assert st == 200 and json.loads(answer)["result"] == "refused"
    assert [e["type"] for e in running.events()] == ([] if running.which == "b" else ["unknown"])
    assert capsys.readouterr().err == ""


@pytest.mark.parametrize("which", ["a", "c"])
def test_a_known_type_is_still_logged(tmp_path, which):
    r = Running(which, tmp_path)
    try:
        for kind in ("request", "keep"):
            raw_post(r.port, "/submit", body({"type": kind, "hex": "00"}))
        assert [(e["type"], e["result"]) for e in r.events()] == [("request", "refused"), ("keep", "refused")]
    finally:
        r.end()


@pytest.mark.parametrize("raw", [b"{", b"\xff", b"[]", b"{}", b'{"type":"keep","hex":"zz"}',
                                 b'{"type":"keep","hex":5}', b"[" * 60000],
                         ids=["cut", "not-utf8", "list", "empty", "not-hex", "number", "deep"])
def test_a_bad_body_is_a_400_without_a_stack_trace(running, capsys, raw):
    assert raw_post(running.port, "/submit", raw)[0] == 400
    assert running.size() == 0 and capsys.readouterr().err == ""


def test_b_logs_no_turn_number_that_is_not_a_number(tmp_path):
    from fetchers.b.oracle import Oracle
    o = Oracle(conf(tmp_path))
    core = Snapshot(1800014400, 120, file_hash=bytes(32)).core
    o._on_proposal({"export_time": 1800014400, "t": "9" * 60000, "core": core.hex(), "sig": "00", "b_hash": "00",
                    "records": []}, 1)
    text = (tmp_path / "events.jsonl").read_text()
    assert len(text) < 1000 and json.loads(text)["result"] == "drop"


def test_the_log_of_each_fetcher_stays_under_its_limit(running):
    for i in range(700):
        running.log("note", n=i, msg="x" * 50000)                            # about 35 MB in all
        assert running.size() <= LIMIT
    names = sorted(n for n in os.listdir(os.path.dirname(running.path)) if n.startswith("events"))
    assert names == ["events.jsonl", "events.jsonl.1"]
    assert os.path.getsize(running.path + ".1") <= LIMIT
    with open(running.path + ".1") as f:
        kept = [json.loads(line)["n"] for line in f] + [e["n"] for e in running.events()]
    assert kept == list(range(700 - len(kept), 700)) and len(kept) > 330     # the newest lines, none missing


def test_a_line_that_is_too_long_keeps_its_name_and_time(running):
    running.log("check", user_ids=[2 ** 32 - 1] * 8192)                      # the longest real one stays whole
    running.log("check", user_ids=[2 ** 32 - 1] * 100000)
    whole, cut = running.events()
    assert len(whole["user_ids"]) == 8192
    assert set(cut) == {"ev", "vt", "too_long"} and cut["ev"] == "check" and cut["too_long"] > 1000000


def test_the_log_goes_on_after_a_failed_change_of_files(tmp_path, monkeypatch):
    from fetchers.eventlog import EventLog
    path = tmp_path / "events.jsonl"
    old = tmp_path / "events.jsonl.1"
    line = json.dumps({"ev": "x", "vt": 1}) + "\n"
    log = EventLog(str(path), max_bytes=len(line) * 3)
    for _ in range(3):
        log.write(line)

    def broken(*a, **kw):
        raise OSError(28, "No space left on device")
    with monkeypatch.context() as m:                                         # the rename fails
        m.setattr(os, "replace", broken)
        for _ in range(2):
            with pytest.raises(OSError):
                log.write(line)
    assert path.read_text() == line * 3 and not old.exists()
    first = [log._open]
    with monkeypatch.context() as m:                                         # the rename works, the new file fails
        m.setattr(log, "_open", lambda: first.pop()() if first else broken())
        for _ in range(2):
            with pytest.raises(OSError):
                log.write(line)
    assert not path.exists() and old.read_text() == line * 3
    log.write(line)
    assert path.read_text() == line and old.read_text() == line * 3


def test_a_log_taken_away_from_outside_is_no_error(tmp_path):
    from fetchers.eventlog import EventLog
    path = tmp_path / "events.jsonl"
    line = json.dumps({"ev": "x", "vt": 1}) + "\n"
    log = EventLog(str(path), max_bytes=len(line) * 3)
    for _ in range(3):
        log.write(line)
    path.unlink()
    log.write(line)                                                          # the change of files finds no file
    assert path.read_text() == line and not (tmp_path / "events.jsonl.1").exists()
