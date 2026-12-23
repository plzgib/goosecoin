"""A log line that cannot be written costs that line and nothing else, and fetcher B ends as a program when one of
the threads it needs has ended, so that whatever started it can start it again."""
import json
import os
import socket
import subprocess
import sys
import threading
import time
import urllib.request

import pytest

from fetchers import wire
from fetchers.tests.helpers import ROOT, body, conf, raw_post
from fetchers.tests.test_event_log import Running

needs_dev_full = pytest.mark.skipif(not os.path.exists("/dev/full"), reason="needs /dev/full")

# fetcher B's real program on a chain copy that needs no node. The first argument after the config names the
# function that ends at once ("none" for none), the second how it ends.
B_PROGRAM = """
import sys, threading
sys.path[:0] = %r
import fetchers.b.__main__ as m
from fetchers import wire
from fetchers.b import oracle, store
which, how, slow = sys.argv[2:5]
oracle.net.get_json = lambda *a, **kw: {}
oracle.ChainView.sync = lambda self, lock: setattr(self, "synced", True)
def ends(self, *a):
    if slow != "none":
        for _ in range(40):
            self.sender.post(slow, {})
    if how == "error":
        raise RuntimeError("the test ends this thread")
    if how == "exit":
        sys.exit(0)
ends.__name__ = which
owners = {"worker": store.Store, "serve_forever": wire.BoundedThreadingHTTPServer}
if which != "none":
    setattr(owners.get(which, oracle.Oracle), which, ends)
sys.argv[1:] = sys.argv[1:2]
m.main()
""" % ([ROOT, os.path.join(ROOT, "chain3")],)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Program:
    """A fetcher as a program of its own. With full=True its event log, stdout and stderr are on a full disk."""

    def __init__(self, which, tmp, full=False, broken="none", how="error", slow="none"):
        self.port = free_port()
        path, data = tmp / "conf.json", tmp / "data"
        data.mkdir()
        path.write_text(json.dumps(conf(data, listen="127.0.0.1:%d" % self.port)))
        if full:
            os.symlink("/dev/full", str(data / "events.jsonl"))
        if which == "b":
            cmd = [sys.executable, "-c", B_PROGRAM, str(path), broken, how, slow]
        else:
            cmd = [sys.executable, "-m", "fetchers." + which, str(path)]
        self.said = tmp / "said.txt"
        out = open("/dev/full" if full else str(self.said), "w")
        env = dict(os.environ, PYTHONPATH=os.pathsep.join([ROOT, os.path.join(ROOT, "chain3")]))
        self.p = subprocess.Popen(cmd, cwd=ROOT, env=env, stdout=out, stderr=out)
        out.close()

    def answers(self, seconds=20):
        end = time.monotonic() + seconds
        while time.monotonic() < end and self.p.poll() is None:
            try:
                with urllib.request.urlopen("http://127.0.0.1:%d/status" % self.port, timeout=2) as r:
                    return r.status == 200
            except OSError:
                time.sleep(0.1)
        return False

    def stop(self):
        self.p.kill()
        self.p.wait()


@pytest.fixture
def program(tmp_path):
    made = []

    def make(which, **kw):
        made.append(Program(which, tmp_path, **kw))
        return made[-1]
    yield make
    for p in made:
        p.stop()


# ------------------------------------------------------------------------------- a log that cannot be written

@needs_dev_full
@pytest.mark.parametrize("which", ["a", "b", "c"])
def test_a_fetcher_starts_and_goes_on_when_nothing_can_be_logged(program, which):
    f = program(which, full=True)
    assert f.answers()
    for _ in range(3):
        status, answer = raw_post(f.port, "/submit", body({"type": "keep", "hex": "00"}))
        if which != "c":                                     # C takes records after its first sync: here there is no node
            assert status == 200 and json.loads(answer)["result"] == "refused"
        time.sleep(0.7)
    assert f.p.poll() is None and f.answers()


@pytest.mark.parametrize("which", ["a", "b", "c"])
def test_a_log_that_cannot_be_opened_at_the_start_is_opened_later(tmp_path, which):
    (tmp_path / "events.jsonl").mkdir()                      # stands for a full disk: the open fails
    r = Running(which, tmp_path)
    try:
        r.log("note", n=1)
        (tmp_path / "events.jsonl").rmdir()
        r.log("note", n=2)
        assert [e["n"] for e in r.events()] == [2]
    finally:
        r.end()


def test_the_front_door_stays_open_when_stderr_cannot_be_written(monkeypatch):
    """The server says on stderr that a connection could not be handled, from the thread that takes them all."""
    class Full:
        def write(self, text):
            raise OSError(28, "No space left on device")

        def flush(self):
            pass

    class Hello(wire.DeadlineHandler):
        def log_message(self, *a):
            pass

        def do_POST(self):
            self.send_response(200)
            self.send_header("Content-Length", "0")
            self.end_headers()

    srv = wire.BoundedThreadingHTTPServer(("127.0.0.1", 0), Hello)
    failures = [RuntimeError("can't start new thread")]
    real = wire.ThreadingHTTPServer.process_request

    def process_request(self, *a):
        if failures:
            raise failures.pop()
        real(self, *a)
    monkeypatch.setattr(wire.ThreadingHTTPServer, "process_request", process_request)
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    with monkeypatch.context() as m:
        m.setattr(sys, "stderr", Full())
        t.start()
        assert raw_post(srv.server_address[1], "/", b"")[0] is None and not failures
        t.join(1)
        alive = t.is_alive()
    assert alive and raw_post(srv.server_address[1], "/", b"")[0] == 200
    srv.shutdown()
    srv.server_close()


# ------------------------------------------------------------------------------- the threads of fetcher B

@pytest.mark.parametrize("which, how", [("worker", "error"), ("chain_loop", "error"), ("fetch_loop", "error"),
                                        ("tick_loop", "error"), ("serve_forever", "error"), ("worker", "return"),
                                        ("tick_loop", "exit")])
def test_b_ends_when_a_thread_it_needs_has_ended(program, which, how):
    f = program("b", broken=which, how=how)
    assert f.p.wait(20) == 1
    assert "the thread %s has ended" % which in f.said.read_text()


@needs_dev_full
def test_b_ends_also_when_it_cannot_say_so(program):
    assert program("b", full=True, broken="tick_loop").p.wait(20) == 1


def test_b_ends_without_waiting_for_a_slow_peer(program):
    with socket.socket() as peer:                            # takes connections and never answers
        peer.bind(("127.0.0.1", 0))
        peer.listen(50)
        f = program("b", broken="tick_loop", slow="http://127.0.0.1:%d/" % peer.getsockname()[1])
        assert f.p.wait(12) == 1


def test_b_goes_on_while_all_its_threads_do(program):
    f = program("b")
    assert f.answers()
    time.sleep(3)
    assert f.p.poll() is None and f.answers()
