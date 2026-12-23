"""The answer round of 08 section 9, in one process: no network, two fetchers, messages carried by hand."""
import json
import tempfile
import time

from goose3 import crypto
from goose3.chain import Wallet
from goose3.difficulty import HeaderChain
from goose3.params import ORACLE_SECRETS
from goose3.records import sign_request
from goose3.state import SciState, State, User, ZERO32

from fetchers.a import core as C
from fetchers.a import recs
from fetchers.a.fetcher import FileData, Fetcher

OV = {"REBIND_BLOCKS": 240}
E = 1800000000 - 1800000000 % 43200 + 43200 * 3           # (E // 14400) % 3 == 0: position 0 has turn 0


def make(pos, users, files_users, work):
    from goose3 import get_params
    p = get_params("goosecoin-3-test", genesis_time=1800000000, **OV)
    pks = sorted(crypto.wallet_keys(s)[0] for s in ORACLE_SECRETS)
    sec = {pks.index(crypto.wallet_keys(s)[0]): s for s in ORACLE_SECRETS}[pos]
    ready = E + 1 + 1200
    conf = {"position": pos, "secret_hex": sec.hex(), "listen": "127.0.0.1:1", "peers": {"0": "u0", "1": "u1", "2": "u2"},
            "node": "http://127.0.0.1:1", "view": "a", "kessler": "http://127.0.0.1:1", "data_dir": work,
            "net": "goosecoin-3-test", "genesis_time": 1800000000, "params_overrides": OV,
            "clock": {"v0": ready + 10, "r0": time.time(), "scale": 1.0}}
    f = Fetcher(conf)
    g = f.chain.states[0]
    S = State.from_accounts({}, sci=SciState(g.sci.oracles, users=users))
    f.chain.hc = HeaderChain.synthetic(p, 100)
    f.chain.states = {h: S for h in range(0, 101)}
    f.chain.synced = True
    f.chain._pub()
    f.refresh_idx()
    f.files[E] = FileData(E, bytes(32), files_users, E + 1, ready)
    f.newest_export = E
    f.sent = []
    f.out.put = lambda key, m: f.sent.append(({"u0": 0, "u1": 1, "u2": 2}.get(key, key), m.url, json.loads(m.body)))
    return f, p


def test_answer_round_and_proposal_back():
    ws = [Wallet.from_int(3000 + i) for i in range(5)]
    users = [User(21, ws[1].addr, 10, ZERO32, 0, 5, 79, 9, 0)]
    fu = {21: ("n [%s]" % C.code_of(ws[2].addr), 79, 5), 22: ("m [%s]" % C.code_of(ws[3].addr), 79, 7)}
    a, p = make(0, users, fu, tempfile.mkdtemp())
    b, _ = make(1, users, fu, tempfile.mkdtemp())
    assert a.pos == 0 and b.pos == 1

    def req(uid, w, made, old=None):
        o = None if old is None else (old.pk, old.sk)
        return recs.parse("request", sign_request(p, uid, w.addr, made, w.pk, w.sk, old=o).encode())

    r_a = req(21, ws[2], 60)                         # only A holds it: a wait starts (how 0)
    r_b = req(21, ws[2], 60, old=ws[1])              # only B holds this one: with the agreement, too young
    assert recs.better(r_b, r_a)
    a.store.req[21] = r_a
    b.store.req[21] = r_b
    a.proposer_tick(a.clock.now(), True)
    props = [m for m in a.sent if m[1].endswith("/oracle/proposal")]
    assert {m[0] for m in props} == {1, 2}
    msg = props[0][2]
    assert C.parse_core(bytes.fromhex(msg["core"]))[3] == [(21, ws[2].addr, 0)] and msg["records"] == []
    a.sent.clear()
    # B takes the proposal: it holds the agreed request, which gives no candidate; its build differs. B answers.
    b.on_proposal(msg, 0)
    ans = [m for m in b.sent if m[1].endswith("/oracle/answer")]
    assert len(ans) == 1 and ans[0][0] == 0
    body = ans[0][2]
    assert body["user_ids"] == [21] and r_b.raw.hex() in {r["hex"] for r in body["records"]}
    assert not [m for m in b.sent if m[1].endswith("/oracle/signature")]
    # a second identical check carries nothing new: no second answer
    n = len(b.sent)
    b.eval_one(0, b.pending[0])
    assert len(b.sent) == n
    # A takes the answer, builds again, and sends a changed proposal to all
    a.on_answer(body, 1)
    props = [m for m in a.sent if m[1].endswith("/oracle/proposal")]
    assert {m[0] for m in props} == {1, 2}
    msg2 = props[0][2]
    assert msg2["core"] != msg["core"] and C.parse_core(bytes.fromhex(msg2["core"]))[3] == []
    assert msg2["user_ids"] == [21] and msg2["records"] == []        # A uses the record that B sent, B has it
    assert "user_ids" not in props[1][2] and props[1][2]["records"] == []
    assert r_b.raw in a.pt.answers
    b.sent.clear()
    b.on_proposal(msg2, 0)
    sig = [m for m in b.sent if m[1].endswith("/oracle/signature")]
    assert len(sig) == 2
    assert len(b.finished) == 1 and b.finished[0]["signers"] == 2        # proposer's and its own
    # an answer for a core that was never proposed, or from a stranger, is ignored
    before = len(a.sent)
    a.on_answer(dict(body, core="00" * 80), 1)
    a.on_answer(body, 7)
    assert len(a.sent) == before


def test_proposal_of_a_wrong_turn_is_dropped():
    ws = [Wallet.from_int(3000 + i) for i in range(3)]
    fu = {21: ("n", 79, 5)}
    a, p = make(0, [], fu, tempfile.mkdtemp())
    b, _ = make(1, [], fu, tempfile.mkdtemp())
    a.proposer_tick(a.clock.now(), True)
    msg = [m for m in a.sent if m[1].endswith("/oracle/proposal")][0][2]
    b.sent.clear()
    b.on_proposal(dict(msg, t=1), 0)                 # t = 1 belongs to position 1, not to the signer of the key
    assert not b.sent and 0 not in b.pending
    b.on_proposal(dict(msg, sig="00" * 2420), 0)
    assert not b.sent and 0 not in b.pending


def test_copy_life_and_fixed_set():
    ws = [Wallet.from_int(3000 + i) for i in range(3)]
    fu = {21: ("n [%s]" % C.code_of(ws[2].addr), 79, 5)}
    a, p = make(0, [], fu, tempfile.mkdtemp())
    b, _ = make(1, [], fu, tempfile.mkdtemp())
    a.proposer_tick(a.clock.now(), True)
    msg = [m for m in a.sent if m[1].endswith("/oracle/proposal")][0][2]
    b.on_proposal(msg, 0)
    assert 0 in b.copies
    r = recs.parse("request", sign_request(p, 21, ws[2].addr, 60, ws[2].pk, ws[2].sk).encode())
    b.store.req[21] = r                                  # handed in after the copy was taken
    assert r.raw not in {x.raw for x in b.copies[0].fixed}
    b.expire_copies(b.clock.now() + 299)
    assert 0 in b.copies
    b.expire_copies(b.clock.now() + 301)
    assert 0 not in b.copies


def test_fixed_set_knob_off_uses_live_records():
    ws = [Wallet.from_int(3000 + i) for i in range(3)]
    fu = {21: ("n [%s]" % C.code_of(ws[2].addr), 79, 5)}
    a, p = make(0, [], fu, tempfile.mkdtemp())
    a.knobs["fixed_set"] = False
    a.proposer_tick(a.clock.now(), True)
    first = a.pt.last_core
    r = recs.parse("request", sign_request(p, 21, ws[2].addr, 60, ws[2].pk, ws[2].sk).encode())
    a.store.req[21] = r
    a.pt.built_tip = None
    a.proposer_tick(a.clock.now(), True)
    assert a.pt.last_core != first
