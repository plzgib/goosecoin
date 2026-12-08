"""PW-1 to PW-4: work."""
import struct

import pytest

from goose3 import chain as gchain, codec
from nodehelp import NOW
from goose3.params import MAX
from poolhelp import Env, easy


@pytest.fixture
def env(tmp_path):
    e = Env(tmp_path)
    yield e
    e.close()


def test_PW1_one_template_for_all_sessions_only_the_extranonce_differs(env):
    ss = [env.session(i) for i in range(1, 6)]
    ws = [env.pool.work(s["session"], NOW) for s in ss]
    assert all(w["ok"] for w in ws)
    for w, s in zip(ws, ss):
        assert w["header"][:178] == ws[0]["header"][:178]
        assert struct.unpack_from("<Q", w["header"], 178)[0] == s["extranonce"]
        assert w["header"][186:] == bytes(8) and len(w["header"]) == 194
        assert w["target"] == ws[0]["target"] and w["height"] == 1
    assert len({w["job"] for w in ws}) == 5
    assert env.pool._tid == 1                                  # one template was built


def test_PW1_handing_out_work_costs_no_template_check_and_no_signature(env, monkeypatch):
    s = env.session(1)
    env.pool.work(s["session"], NOW)
    calls = []
    real = env.core.template
    monkeypatch.setattr(env.core, "template", lambda *a, **k: calls.append(1) or real(*a, **k))
    for i in range(50):
        assert env.pool.work(s["session"], NOW + i % 14)["ok"]
    assert calls == []


def test_PW1_a_new_template_when_the_tip_changes_and_at_most_every_15_seconds_otherwise(env):
    s = env.session(1)
    w0 = env.pool.work(s["session"], NOW)
    assert env.pool.work(s["session"], NOW + 14)["job"] == w0["job"]
    w1 = env.pool.work(s["session"], NOW + 15)
    assert w1["job"] != w0["job"] and w1["header"][:42] == w0["header"][:42]
    assert struct.unpack_from("<Q", w1["header"], 42)[0] == NOW + 15                   # the clock enters the template
    c = gchain.Chain(env.p)
    blk = c.extend(gchain.Wallet.from_int(77).addr, extranonce=5)
    assert env.core.offer_block("x", blk, NOW + 31).status == "accepted"
    w2 = env.pool.work(s["session"], NOW + 31)                                          # at once, not after 15 s
    assert w2["height"] == 2 and w2["header"][10:42] == env.core.tip.id


def test_PW1_a_template_is_what_the_core_builds_for_the_operator_and_the_split(env):
    s = env.session(1)
    w = env.pool.work(s["session"], NOW)
    hdr = codec.decode_header(w["header"])
    assert hdr.miner == env.operator and hdr.extranonce == s["extranonce"]
    t = env.core.template(env.operator, (), NOW)
    assert t[0][:178] == w["header"][:178]                                           # an empty window: an empty split


def test_PW2_the_last_3_templates_of_the_tip_stay_valid_older_ones_and_other_tips_are_old_job(env):
    s = env.session(1)
    jobs = []
    for i in range(5):
        jobs.append(env.pool.work(s["session"], NOW + 30 * i)["job"])
    assert len(set(jobs)) == 5
    p = env.pool
    for j in jobs[:2]:
        assert p.share(s["session"], j, 1, NOW + 120)["error"] == "old_job"
    for j in jobs[2:]:
        assert p.share(s["session"], j, 2, NOW + 120).get("error") != "old_job"
    # another tip: every job is old
    c = gchain.Chain(env.p)
    env.core.offer_block("x", c.extend(gchain.Wallet.from_int(77).addr), NOW + 121)
    for j in jobs[2:]:
        assert p.share(s["session"], j, 3, NOW + 122)["error"] == "old_job"


def test_PW2_a_job_of_another_session_or_a_damaged_job_is_old_job(env):
    a, b = env.session(1), env.session(2)
    ja = env.pool.work(a["session"], NOW)["job"]
    jb = env.pool.work(b["session"], NOW)["job"]
    for bad in (jb, ja[:-1], "", "zz." + a["session"], ja.replace(".", ""), 5, None, ja + "x", "1." * 100):
        assert env.pool.share(a["session"], bad, 1, NOW)["error"] == "old_job"


def test_PW3_the_share_target_is_64_times_the_target_capped_at_the_pow_limit(tmp_path):
    for start, limit in ((MAX >> 12, MAX >> 4), (MAX >> 9, MAX >> 4)):
        e = Env(tmp_path, params=easy(START_TARGET=start, POW_LIMIT=limit), name=f"n{start}")
        s = e.session(1)
        w = e.pool.work(s["session"], NOW)
        t, st = int.from_bytes(w["target"], "big"), int.from_bytes(w["share_target"], "big")
        assert t == start and st == min(limit, 64 * t)
        e.close()


def test_PW4_while_the_core_is_not_ready_the_pool_hands_out_no_work(tmp_path):
    e = Env(tmp_path)
    e.core.min_work = 10 ** 30
    s = e.session(1)
    assert e.pool.work(s["session"], NOW)["error"] == "not_ready"
    e.core.min_work = 0
    assert e.pool.work(s["session"], NOW)["ok"]
    e.core._version_work = e.core.tip.work + 10 ** 70   # a newer-version chain far ahead of the tip (07 §5)
    e.core._version_update()
    assert e.pool.work(s["session"], NOW + 31)["error"] == "not_ready"
    e.close()


def test_PW4b_no_work_before_the_clock_reaches_the_tips_time_at_height_0_the_genesis_time(env):
    s = env.session(1)["session"]
    g = env.core.tip.time                                      # height 0: the genesis time (07 §3, node policy)
    assert env.core.not_yet(g - 1) and not env.core.not_yet(g)
    r = env.pool.work(s, g - 1)
    assert r["ok"] is False and r["error"] == "not_ready" and "not yet" in r["detail"]
    assert env.pool.work(s, g)["ok"]
    assert env.pool.work(s, NOW)["ok"]


def test_PW_work_of_no_session_is_no_session(env):
    for bad in ("x", "", None, 5, b"abc", "0" * 32):
        assert env.pool.work(bad, NOW)["error"] == "no_session"


def test_PW_a_session_past_its_expiry_or_idle_for_an_hour_ends(env):
    r = env.session(1, expiry=NOW + 100)
    assert env.pool.work(r["session"], NOW + 100)["error"] == "no_session"
    r = env.session(2, expiry=NOW + 90000 - 5000)
    assert env.pool.work(r["session"], NOW + 3599)["ok"]
    assert env.pool.work(r["session"], NOW + 3599 + 3600)["error"] == "no_session"


def test_tick_ends_expired_sessions_and_says_so_and_status_tells_members_shares_hashrate_and_blocks(env):
    from poolhelp import Rig, feed
    a, b = Rig(env, 1), Rig(env, 2)
    feed(env, [a, a, b], 4)
    st = env.pool.status(env.now)
    assert st["members"] == 2 and st["shares"] == 12 and st["blocks_found"] == 0 and st["sessions"] == 2
    assert st["hashrate"] > 0
    ev = env.pool.tick(NOW + 3600 + 100)
    assert sorted(e["kind"] for e in ev) == ["session_end", "session_end"] and {e["why"] for e in ev} == {"expired"}
    assert env.pool.status(NOW + 3700)["sessions"] == 0
    assert env.pool.status(NOW + 3700)["shares"] == 12                   # the shares stay: the window is not the session
