"""The dev wallet (g, 2026-12-02; 03 §3.1, §4.1) in the places the reviews found untested: as the
miner, as a split member, as a sender that spends fee income of the same block, as a science user's
address, and when the reward is below 100 units."""
from goose3 import chain as gchain, invariants
from goose3.params import DEV_SECRET, POOL, VAULT

from helpers import acct, chain_at, dev_of, fast, fee_split, mtot, pool_of, reward_of, short, total_of, user, wallet

M, A, B = wallet(1), wallet(2), wallet(3)
D = gchain.Wallet(DEV_SECRET)          # the public dev wallet of the test networks (06 §1)


def test_the_dev_wallet_is_the_test_networks_dev_addr():
    assert D.addr == fast().DEV_ADDR == short().DEV_ADDR


def test_dev_addr_as_the_miner_gets_both_parts():
    p = fast()
    c = chain_at(p, {}, 0)
    c.extend(D.addr)
    r = reward_of(p)
    assert c.state.balance(D.addr) == dev_of(r) + mtot(r)
    assert c.state.balance(POOL) + c.state.balance(VAULT) + c.state.balance(D.addr) == r == c.state.mined
    invariants.check_state(p, c.state, 1)


def test_dev_addr_as_a_split_member():
    p = fast()
    c = chain_at(p, {}, 0)
    c.extend(M.addr, split=[(A.addr, 1), (D.addr, 3)])
    r = reward_of(p)
    assert c.state.balance(D.addr) == dev_of(r) + mtot(r) * 3 // 4
    assert c.state.balance(A.addr) == mtot(r) // 4
    invariants.check_state(p, c.state, 1)


def test_dev_addr_spends_fee_income_from_earlier_in_the_same_block():
    p = fast()
    start = 50_000_000
    c = chain_at(p, {A.addr: acct(balance=start), D.addr: acct(balance=start)}, 0, mined=2 * start)
    fee_a = p.MIN_FEE * 7 + 3
    _, dev_a, _ = fee_split(fee_a)
    t1 = A.send(p, B.addr, 1_000, fee_a, nonce=0)
    # the dev wallet sends all it has, plus what the first send's fee just gave it
    t2 = D.send(p, B.addr, start + dev_a - p.MIN_FEE, p.MIN_FEE, nonce=0)
    c.extend(M.addr, txs=[t1, t2])
    r = reward_of(p, 2 * start)
    assert c.state.balance(D.addr) == fee_split(p.MIN_FEE)[1] + dev_of(r)
    assert total_of(p, c.state, 1) == c.state.mined == 2 * start + r
    invariants.check_state(p, c.state, 1)
    # one unit more than it holds after the first send is refused
    c = chain_at(p, {A.addr: acct(balance=start), D.addr: acct(balance=start)}, 0, mined=2 * start)
    t2 = D.send(p, B.addr, start + dev_a - p.MIN_FEE + 1, p.MIN_FEE, nonce=0)
    import pytest
    from goose3.errors import BlockError
    with pytest.raises(BlockError) as e:
        c.build(M.addr, txs=[t1, t2])
    assert e.value.code == "E_TX_FUNDS"


def test_a_reward_below_100_units_pays_no_dev_share_and_creates_no_account():
    p = fast()
    mined = p.MAX_SUPPLY - 99 * p.EMISSION_K
    assert reward_of(p, mined) == 99
    c = chain_at(p, {}, 0, mined=mined)
    c.extend(M.addr)
    assert D.addr not in c.state.accounts
    rest = 99
    assert c.state.balance(M.addr) == rest // 5 and c.state.balance(POOL) == rest * 3 // 10
    assert c.state.mined == mined + 99


def test_a_science_user_paid_at_the_dev_address():
    p = short()
    users = [user(1, D.addr, elig=5000, booked=[(2, 1000), (8, 5000)]),
             user(2, B.addr, elig=4000, booked=[(3, 2000), (9, 4000)])]
    c = chain_at(p, {POOL: acct(balance=1_000_000), VAULT: acct(balance=2_000_000)}, 9, users=users)
    c.extend(M.addr)
    r = reward_of(p)
    s = c.state
    v = list(s.get(D.addr).vesting)
    h = list(s.get(D.addr).held)
    assert v == [666_666, 666_666] and h == [1_333_333, 10 + p.HOLD_BLOCKS]       # as for any other user
    assert s.balance(D.addr) == dev_of(r)                                          # the dev share is plain balance
    assert s.balance(POOL) == 1 + pool_of(r)


# ---- DEV_SHARE 0: no dev share (goosecoin-main, g 2026-12-08; 03 §3.1, §4.1, 06 §1)

def test_with_no_dev_share_the_reward_is_split_20_30_50_and_the_dev_wallet_gets_nothing():
    from goose3.params import BURN
    p = fast(DEV_SHARE=0)
    start = 50_000_000
    c = chain_at(p, {A.addr: acct(balance=start)}, 0, mined=start)
    fee = p.MIN_FEE * 7 + 3
    c.extend(M.addr, txs=[A.send(p, B.addr, 1_000, fee, nonce=0)])
    r = reward_of(p, start)
    burn = fee * 3 // 10
    assert c.state.balance(D.addr) == 0
    assert c.state.balance(M.addr) == r // 5
    assert c.state.balance(POOL) == r * 3 // 10 + (fee - burn)
    assert c.state.balance(VAULT) == r - r // 5 - r * 3 // 10
    assert c.state.balance(BURN) == burn
    assert total_of(p, c.state, 1) == c.state.mined == start + r
    invariants.check_state(p, c.state, 1)


def test_the_fee_parts_with_no_dev_share():
    from goose3.transition import fee_parts
    for fee in (0, 1, 3, 9, 10, 1_000_003, 10**15 + 7):
        pool, dev, burn = fee_parts(fee, 0)
        assert (dev, burn, pool + dev + burn) == (0, fee * 3 // 10, fee)
        assert fee_parts(fee, 1) == fee_parts(fee) == fee_split(fee)


def test_the_dev_share_is_hashed_only_when_it_is_0():
    from goose3.params import get_params
    from goose3.errors import ParamError
    import pytest
    a, b = fast(), fast(DEV_SHARE=0)
    assert a.PARAMS_HASH != b.PARAMS_HASH and a.CHAIN_ID != b.CHAIN_ID
    assert get_params("goosecoin-main-rehearsal").DEV_SHARE == 0
    for net in ("goosecoin-3-rehearsal", "goosecoin-3-xmrig"):
        assert get_params(net).DEV_SHARE == 1
        with pytest.raises(ParamError, match="DEV_SHARE 1"):
            get_params(net, DEV_SHARE=0)
    with pytest.raises(ParamError, match="DEV_SHARE 0"):
        get_params("goosecoin-main-rehearsal", DEV_SHARE=1)
    with pytest.raises(ParamError, match="DEV_SHARE must be 0 or 1"):
        fast(DEV_SHARE=2)
