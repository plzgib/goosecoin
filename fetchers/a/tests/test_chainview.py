"""Tests for Fetcher A ChainView catch-up state pruning and partial progress publishing."""
from types import SimpleNamespace
import pytest

from fetchers.a.chainview import ChainView


class FakeHeaderChain:
    def __init__(self, g0):
        self.g0 = g0
        self.ids = {g0: bytes([0] * 32)}
        self.times = {g0: 1_700_000_000}
        self.tip_height = g0

    @property
    def tip_id(self):
        return self.ids[self.tip_height]

    @property
    def tip_time(self):
        return self.times[self.tip_height]

    def id_at(self, h):
        return self.ids.get(h)

    def append(self, h, bid):
        self.ids[h] = bid
        self.times[h] = 1_700_000_000 + h
        self.tip_height = h


def _make_view(keep=4):
    p = SimpleNamespace(GENESIS_HEIGHT=0, genesis_state=lambda: {"h": 0})
    cv = ChainView.__new__(ChainView)
    cv.p = p
    cv.node = "http://127.0.0.1:9"
    cv.view = "v"
    cv.KEEP = keep
    cv.g0 = 0
    cv.hc = FakeHeaderChain(0)
    cv.states = {0: {"h": 0}}
    cv.flags = {}
    cv._pub()
    return cv


def test_sync_prunes_states_incrementally_during_catchup():
    cv = _make_view(keep=4)
    total = 25
    max_states = 0

    def fake_apply(raw):
        nonlocal max_states
        h = int.from_bytes(raw, "big")
        cv.hc.append(h, bytes([h & 0xFF] * 32))
        cv.states[h] = {"h": h}
        max_states = max(max_states, len(cv.states))
        return True

    def fake_get(path):
        if path == "/tip":
            return {"height": total, "id": bytes([total & 0xFF] * 32).hex()}
        if path.startswith("/blocks?from="):
            start = int(path.split("from=")[1].split("&")[0])
            end = min(total, start + 9)
            blocks = []
            for h in range(start, end + 1):
                prev = bytes([(h - 1) & 0xFF] * 32).hex()
                blocks.append({"height": h, "prev": prev, "hex": h.to_bytes(4, "big").hex()})
            return {"blocks": blocks}
        raise AssertionError(f"unexpected path {path}")

    cv._apply = fake_apply
    cv._get = fake_get

    assert cv.sync() is True
    assert cv.tip == total
    assert cv.pub.tip == total
    # Peak states during catch-up never exceeds KEEP + 2 (before the per-block prune runs).
    assert max_states <= cv.KEEP + 2
    assert len(cv.states) <= cv.KEEP + 1
    assert min(cv.states) == total - cv.KEEP


def test_sync_publishes_and_prunes_completed_progress_on_interrupted_catchup():
    cv = _make_view(keep=3)
    calls = 0

    def fake_apply(raw):
        h = int.from_bytes(raw, "big")
        cv.hc.append(h, bytes([h & 0xFF] * 32))
        cv.states[h] = {"h": h}
        return True

    def fake_get(path):
        nonlocal calls
        if path == "/tip":
            return {"height": 20, "id": bytes([20] * 32).hex()}
        if path.startswith("/blocks?from="):
            calls += 1
            if calls == 2:
                raise RuntimeError("simulated mid-sync network failure")
            blocks = []
            for h in range(1, 11):
                prev = bytes([(h - 1) & 0xFF] * 32).hex()
                blocks.append({"height": h, "prev": prev, "hex": h.to_bytes(4, "big").hex()})
            return {"blocks": blocks}
        raise AssertionError(f"unexpected path {path}")

    cv._apply = fake_apply
    cv._get = fake_get

    with pytest.raises(RuntimeError, match="simulated mid-sync network failure"):
        cv.sync()
    assert cv.tip == 10
    assert cv.pub.tip == 10
    assert len(cv.states) <= cv.KEEP + 1
    assert min(cv.states) == 10 - cv.KEEP
