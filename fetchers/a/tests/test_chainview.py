"""Fetcher A ChainView: old states go as blocks arrive, and a sync that stops midway still publishes the checked
prefix it reached. Based on the tests in SidGrip's community PR #74 (fix 9)."""
import urllib.error
from types import SimpleNamespace

import pytest

from fetchers.a.chainview import ChainView
from fetchers.wire import Seats


def _bid(h, fork=0):
    return bytes([h & 0xFF, fork] + [0] * 30)


class FakeHeaderChain:
    def __init__(self, g0):
        self.ids = {g0: _bid(g0)}
        self.tip_height = g0

    @property
    def tip_id(self):
        return self.ids[self.tip_height]

    @property
    def tip_time(self):
        return 1_700_000_000 + self.tip_height

    def id_at(self, h):
        return self.ids.get(h)

    def append(self, h, bid):
        self.ids[h] = bid
        self.tip_height = h

    def truncated(self, h):
        c = FakeHeaderChain(0)
        c.ids = {k: v for k, v in self.ids.items() if k <= h}
        c.tip_height = h
        return c


def _view(keep):
    cv = ChainView.__new__(ChainView)
    cv.p = SimpleNamespace(GENESIS_HEIGHT=0, SNAP_AGE_BLOCKS=240, genesis_state=lambda: {"h": 0},
                           ORACLE_KEYS=())
    cv.seats = Seats(())
    cv.node, cv.view, cv.KEEP, cv.step, cv.g0 = "http://127.0.0.1:9", "v", keep, 120, 0
    cv.hc = FakeHeaderChain(0)
    cv.states = {0: {"h": 0}}
    cv.flags = {}
    cv._pub()
    peak = [0]

    def apply(raw):
        h, fork = raw[0] | raw[1] << 8, raw[2]
        cv.hc.append(h, _bid(h, fork))
        cv.states[h] = {"h": h, "fork": fork}
        peak[0] = max(peak[0], len(cv.states))
        return True

    cv._apply = apply
    return cv, peak


def _blocks(start, end, fork=0, first_prev_fork=None):
    out = []
    for h in range(start, end + 1):
        pf = fork if (h != start or first_prev_fork is None) else first_prev_fork
        out.append({"height": h, "prev": _bid(h - 1, pf).hex(),
                    "hex": bytes([h & 0xFF, h >> 8, fork]).hex()})
    return out


def _node(tip, tip_fork=0, ids=None, fail_on_page=None):
    """A fake node: /tip, /block/<h> (ids: height -> fork) and /blocks pages of 10; raises on page fail_on_page."""
    pages = [0]

    def get(path):
        if path == "/tip":
            return {"height": tip, "id": _bid(tip, tip_fork).hex()}
        if path.startswith("/block/"):
            h = int(path.split("/")[2])
            return {"id": _bid(h, (ids or {}).get(h, 0)).hex()}
        if path.startswith("/blocks?from="):
            pages[0] += 1
            if pages[0] == fail_on_page:
                raise RuntimeError("network failure midway")
            a = int(path.split("from=")[1].split("&")[0])
            fork = (ids or {}).get(a, 0)
            prev_fork = (ids or {}).get(a - 1, 0)
            return {"blocks": _blocks(a, min(tip, a + 9), fork, prev_fork)}
        raise AssertionError(path)

    return get


def test_old_states_go_while_catching_up():
    cv, peak = _view(keep=4)
    cv._get = _node(25)
    assert cv.sync() is True
    assert cv.tip == cv.pub.tip == 25
    assert peak[0] <= cv.KEEP + 3, "states pile up during the catch-up"
    assert sorted(cv.states) == [0, *range(25 - cv.KEEP, 26)]        # 0 is a multiple of base_step


def test_a_sync_that_stops_midway_publishes_what_it_checked():
    cv, _ = _view(keep=3)
    cv._get = _node(20, fail_on_page=2)
    with pytest.raises(RuntimeError):
        cv.sync()
    assert cv.tip == 10
    assert cv.pub.tip == 10 and cv.pub.tip_id == _bid(10), "the checked prefix is published"
    assert cv.pub.state == {"h": 10, "fork": 0}
    assert sorted(cv.states) == [0, *range(10 - cv.KEEP, 11)]


def test_an_interrupted_reorg_never_leaves_the_dropped_tip_published():
    cv, _ = _view(keep=50)
    cv._get = _node(12)
    cv.sync()
    assert cv.pub.tip == 12
    # the node now follows another branch from height 9 up; the first page of it fails to download
    ids = {h: 1 for h in range(9, 16)}
    cv._get = _node(15, tip_fork=1, ids=ids, fail_on_page=1)
    with pytest.raises(RuntimeError):
        cv.sync()
    assert cv.tip == 8
    assert cv.pub.tip == 8 and cv.pub.tip_id == _bid(8), "published tip is the common block, not the dropped tip 12"
    # the next sync finishes the switch
    cv._get = _node(15, tip_fork=1, ids=ids)
    assert cv.sync() is True
    assert cv.pub.tip == 15 and cv.pub.tip_id == _bid(15, 1)


def test_nothing_new_changes_nothing():
    cv, _ = _view(keep=4)
    cv._get = _node(5)
    cv.sync()
    pub = cv.pub
    assert cv.sync() is False
    assert cv.pub == pub


def _http_error(path, code):
    return urllib.error.HTTPError("http://127.0.0.1:9" + path, code, "status", {}, None)


def test_busy_node_does_not_roll_the_copy_back():
    cv, _ = _view(keep=20)
    cv._get = _node(10)
    cv.sync()
    assert cv.tip == cv.pub.tip == 10

    def busy(path):
        if path == "/tip":
            return {"height": 11, "id": _bid(11).hex()}
        if path.startswith("/block/"):
            raise _http_error(path, 503)
        raise AssertionError("unexpected call after 503: " + path)

    cv._get = busy
    with pytest.raises(urllib.error.HTTPError):
        cv.sync()
    assert cv.tip == 10, "a 503 must not cut the local chain"
    assert cv.pub.tip == 10 and cv.pub.tip_id == _bid(10)


def test_404_still_means_the_block_is_missing():
    cv, _ = _view(keep=20)
    cv._get = _node(10)
    cv.sync()

    def missing_10(path):
        if path == "/block/10":
            raise _http_error(path, 404)
        return _node(9)(path)

    cv._get = missing_10
    assert cv._node_id(10) is None
    assert cv._node_id(9) == _bid(9)
