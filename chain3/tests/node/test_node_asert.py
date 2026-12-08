"""04 §2 (issue 29): a node follows an ASERT chain past the window: its views keep the anchor block (block 242)."""
import pytest

from goose3 import chain as gchain

from nodehelp import NOW, feed, fork_chain, open_core, wallets
from helpers import fast
from test_node_chain import hdrs


@pytest.fixture(scope="module")
def params():
    return fast(ASERT_HALF_LIFE=3_600)


@pytest.fixture(scope="module")
def main(params):
    """420 blocks with uneven times, so that ASERT moves the target."""
    c = gchain.Chain(params)
    ws = wallets(3)
    blocks = []
    for i in range(420):
        t = c.headers.tip_time + 30 + (7 * i) % 23 - 11
        blocks.append(c.extend(ws[i % 3].addr, split=[(ws[i % 3].addr, 1)], time=t))
    return c, blocks


def bid(core, block):
    return core._bid(block[:194])


def test_the_anchor_is_block_242(params):
    assert params.asert_anchor_height == params.GENESIS_HEIGHT + 242


def test_a_node_follows_an_asert_chain_past_the_window(tmp_path, params, main):
    c, blocks = main
    core = open_core(tmp_path, params)
    feed(core, blocks)
    tip = bid(core, blocks[-1])
    assert core.tree.best_id(c.headers.tip_height) == tip
    assert core.next_target(tip) == c.headers.next_target()
    # the anchor's target differs from START_TARGET, and the targets after it are ASERT's
    assert c.headers.target_at(params.asert_anchor_height) != params.START_TARGET


@pytest.mark.parametrize("fork_at", [380, 200])
def test_a_side_branch_above_or_below_the_anchor(tmp_path, params, main, fork_at):
    c, blocks = main
    core = open_core(tmp_path, params)
    feed(core, blocks)
    n = 430 - fork_at                                     # longer than the main chain
    f, own = fork_chain(params, c, fork_at, n, seed=3, time_step=45)
    r = core.offer_headers("p", hdrs(own), NOW)
    assert r.status == "accepted", r
    assert core.next_target(bid(core, own[-1])) == f.headers.next_target()
