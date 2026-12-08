"""03: what a valid block does to the state, steps A to E, on a View (the private copy of 02 §7.1).

The numbers in the comments are the sections of 03. The checks of 02 §6 are in validity.py; the
sends and admin entries of step B are applied here, one at a time, by the functions validity calls
as it checks each transaction against the running view."""
import bisect
from array import array

from . import science
from .params import BURN, POOL, VAULT
from .state import ZERO32, appended, tidy_account, tidy_user
from .widths import u128, u64


# ---------------------------------------------------------------- 03 §2 step A

class Plan:
    """The amounts that step A fixes from S (03 §2), and `pile`, the science state's pile after the
    update of 08 §6.1 (S's own pile when there is no update)."""
    __slots__ = ("reward", "payout_day", "pool_list", "vault_list", "pool_budget", "vault_budget", "pile")


def spread(params, pile, pool_balance, vault_balance):
    """08 §6.1, at the start of a payout day with gains: (new pile, locked_pool, locked_vault)."""
    days, pool, vault = pile
    if days == 255:                                      # the first payout day with gains
        days, pool, vault = params.SPREAD_DAYS, pool_balance, vault_balance
    if 1 <= days <= params.SPREAD_DAYS:
        locked_pool = u128(pool * (days - 1)) // params.SPREAD_DAYS       # 128-bit product
        locked_vault = u128(vault * (days - 1)) // params.SPREAD_DAYS
        days -= 1
    else:
        locked_pool = locked_vault = 0
    return (days, pool, vault), locked_pool, locked_vault


def step_a(params, S, h):
    """03 §2. Reads only S (03 §1): not the transactions of this block, nor anything it adds."""
    plan = Plan()
    # 03 §2.1
    plan.reward = (params.MAX_SUPPLY - S.mined) // params.EMISSION_K
    # 03 §2.2
    plan.payout_day = h % params.DAY_BLOCKS == 0
    plan.pool_list, plan.vault_list = [], []
    plan.pool_budget = plan.vault_budget = 0
    plan.pile = S.sci.pile
    if not plan.payout_day:
        return plan
    # 03 §2.3 gains: from the bookings of the science users in S (08 §6)
    gains = science.gains(params, S, h)
    if not gains:
        return plan                               # no gains today (fewer than MIN_ACCOUNTS): the pile waits
    total = u128(sum(gains.values()))                   # 03 §2.3: 128 bits
    # 03 §2.4: on a payout day with gains, pile is updated first, from S (08 §6.1)
    plan.pile, locked_pool, locked_vault = spread(params, S.sci.pile, S.get(POOL).balance, S.get(VAULT).balance)
    # 03 §2.4 pool list
    budget = plan.pool_budget = S.get(POOL).balance - locked_pool
    pool = []
    for a in sorted(gains):
        share = u128(budget * gains[a]) // total
        if share > 0:
            pool.append((a, share))
    plan.pool_list = pool
    # 03 §2.5 vault list
    vb = plan.vault_budget = S.get(VAULT).balance - locked_vault
    vault = []
    for a in sorted(gains):
        amt = u128(vb * gains[a]) // total
        if amt > 0:
            vault.append((a, amt))
    plan.vault_list = vault
    return plan


# ---------------------------------------------------------------- 03 §3 step B

def due(gross, drip, release, x):
    """03 §4.8: due(t, x) of a tranche of `gross` whose hold ends at `release`."""
    if x < release:
        return 0
    return u128(gross * min(drip, x - release + 1)) // drip


def fee_parts(fee, dev_share=1):
    """03 §3.1: the fee split 40% goose pool, 30% dev wallet, 30% burned (g, 2026-12-02), as
    (pool, dev, burn); with DEV_SHARE 0 (goosecoin-main, g 2026-12-08) the dev part is 0 and the goose pool has
    70%. The goose pool takes what rounding leaves, so the three add up to the fee."""
    dev = fee * 3 // 10 if dev_share else 0
    burn = fee * 3 // 10
    return fee - dev - burn, dev, burn


def apply_send(params, view, tx):
    """03 §3.1. The caller has checked the send (02 §6.4)."""
    a = view.mut(tx.sender)
    a.balance -= tx.amount + tx.fee
    a.nonce += 1
    if tx.nonce == 0:
        a.pk = tx.pk
    view.mut(tx.to).add_balance(tx.amount)
    pool, dev, burn = fee_parts(tx.fee, params.DEV_SHARE)
    for addr, amt in ((POOL, pool), (params.DEV_ADDR, dev), (BURN, burn)):
        if amt:
            view.mut(addr).add_balance(amt)


def apply_oracle_set_entry(view):
    """03 §3.5. Its effect is step D (08 §5)."""
    view.admin_nonce += 1


# ---------------------------------------------------------------- 03 §4 steps C to E

def apply_after_transactions(params, view, hdr, body, plan, trace=None):
    """Steps C1 to E, after the transactions (step B) have been applied to `view`."""
    h = hdr.height
    S = view.base
    D = params.DAY_BLOCKS

    # ---- 03 §4.1 C1 reward
    members = body.split if body.split else [(hdr.miner, 1)]
    W = sum(w for _, w in members)                       # up to about 10^12: more than 32 bits
    # 1% to the dev wallet, off the top (g, 2026-12-02); none with DEV_SHARE 0 (goosecoin-main, g 2026-12-08)
    dev_part = plan.reward // 100 if params.DEV_SHARE else 0
    rest = plan.reward - dev_part
    miners_total = rest // 5                             # 20% of the rest to the miners (g, 2026-12-02; was 10%)
    paid = 0
    shares = [] if trace is not None else None
    for a, weight in members:
        amt = u128(miners_total * weight) // W            # 03 §4.1: a 128-bit product
        if shares is not None:
            shares.append((a, weight, amt))
        if amt > 0:
            view.mut(a).add_balance(amt)
            paid += amt
    pool_part = rest * 3 // 10                           # 30% of the rest to the goose pool (was 20%); the vault gets what is left
    if dev_part:
        view.mut(params.DEV_ADDR).add_balance(dev_part)
    view.mut(POOL).add_balance(pool_part)
    view.mut(VAULT).add_balance(rest - pool_part - paid)
    view.mined = u64(view.mined + plan.reward)

    # ---- 03 §4.2 C2 the goose pool pays out
    if plan.pool_list:
        total_share = sum(s for _, s in plan.pool_list)
        view.mut(POOL).balance -= total_share
    else:
        total_share = 0

    # ---- 03 §4.3 C3 science drip (tranches that exist in S; this block's new ones start next block)
    for a in sorted(S.vest_idx):
        acc = view.get(a)
        v = acc.vesting
        if not v:
            continue
        pres = acc.presence
        n = bisect.bisect_left(pres, h) - bisect.bisect_left(pres, h - D)      # p < h and p + D >= h
        rate = (D + 4 * n)
        got = 0
        out = array("Q")
        for i in range(0, len(v), 2):
            orig, left = v[i], v[i + 1]
            take = min(left, max(1, u128(orig * rate) // (5 * D * D)))
            left -= take
            got += take
            if left > 0:
                out.append(orig)
                out.append(left)
        if trace is not None:
            trace.setdefault("science_drips", []).append((a, n, got))
        w = view.mut(a)
        w.vesting = out
        if got > 0:
            w.add_balance(got)

    # ---- 03 §4.4 C4 new pool tranches
    for a, amount in plan.pool_list:
        w = view.mut(a)
        w.vesting = appended(w.vesting, amount, amount)

    # ---- 03 §4.5 C5 presence
    for a, _ in members:
        w = view.mut(a)
        w.presence = appended(w.presence, h)

    # ---- 03 §4.6 C6 a waiting oracle set falls due
    science.oracles_fall_due(view, h)

    # ---- 03 §4.7 C7 science records: the snapshot, then the bookings
    if body.snapshots:
        science.apply_snapshot(params, view, body.snapshots[0], h)
    science.book(params, view, [a for a, _ in members], h)

    # ---- 03 §4.8 C8 vault drip
    drip = params.VAULT_DRIP_BLOCKS
    for a in sorted(S.held_idx):
        acc = view.get(a)
        held = acc.held
        if not held:
            continue
        add = 0
        keep = None                  # built only when a tranche is removed
        n = len(held)
        for i in range(0, n, 2):
            release = held[i + 1]
            if release > h:
                # tranches are appended one per payout day with release = day + HOLD_BLOCKS, so
                # `release` ascends and every later tranche is also still waiting: skip them all
                if keep is not None:
                    keep.extend(held[i:])
                break
            gross = held[i]
            k = h - release                       # due(t, h) uses min(drip, k + 1), due(t, h - 1) min(drip, k)
            if k >= drip:
                done = True                       # due(t, h) == due(t, h - 1) == gross: pays nothing more
            else:
                # 03 §4.8: due is a 128-bit product. No width check is made here, because it would run once
                # per tranche (about 9 million times in the worst block). The bounds of 06 §1 make it
                # unnecessary: gross < 2^64 and k + 1 <= drip < 2^32, so the product is below 2^96.
                due_h = gross * (k + 1) // drip
                add += due_h - gross * k // drip
                done = due_h == gross
            if done:
                if keep is None:
                    keep = held[:i]               # removed when due(t, h) == gross (03 §4.8)
            elif keep is not None:
                keep.append(gross)
                keep.append(release)
        if keep is not None:
            view.mut(a).held = keep
        if trace is not None and (add or keep is not None):
            trace.setdefault("vault_drips", []).append((a, add))
        if add:
            view.mut(a).add_balance(add)

    # ---- 03 §4.9 C9 vault set-aside
    if plan.vault_list:
        total_set = sum(x for _, x in plan.vault_list)
        view.mut(VAULT).balance -= total_set
        for a, amount in plan.vault_list:
            w = view.mut(a)
            w.held = appended(w.held, amount, h + params.HOLD_BLOCKS)
    else:
        total_set = 0

    # ---- 03 §4.10 step D admin entries take effect: the oracle sets (there is no blacklist, g 2026-12-02)
    sv = view.sci
    science.apply_oracle_sets(params, view, body, h)
    sv.pile = plan.pile                            # 08 §6.1: the pile as step A left it

    # ---- 03 §4.11 step E daily tidy-up (05 §2)
    if plan.payout_day:
        # An address whose last non-default list is emptied by the tidy-up leaves the state (05 §1).
        for a, acc in S.accounts.items():
            if a in view.touched:
                continue
            w = tidy_account(params, acc, h)
            if w is not None:
                view.touched[a] = w
        for a in list(view.touched):
            acc = view.touched[a]
            w = tidy_account(params, acc, h)
            if w is not None:
                view.touched[a] = w
        for uid in S.sci.sorted_ids:
            u = sv.user(uid)
            w = tidy_user(params, u, h)
            if w is not None:
                sv.touched[uid] = w

    if trace is not None:
        trace["reward"] = plan.reward
        trace["pool_balance"] = S.get(POOL).balance
        trace["vault_balance"] = S.get(VAULT).balance
        trace["pool_budget"] = plan.pool_budget
        trace["vault_budget"] = plan.vault_budget
        trace["pile"] = plan.pile
        trace["pool_paid"] = total_share
        trace["set_aside"] = total_set
        trace["payout_day"] = plan.payout_day
        trace["shares"] = shares
        trace["miners_total"] = miners_total
        trace["pool_part"] = pool_part
        trace["dev_part"] = dev_part
        trace["pool_list"] = list(plan.pool_list)
        trace["vault_list"] = list(plan.vault_list)


def apply_block(params, state, parent, block_bytes, **kw):
    """The public entry point (see block.apply_block)."""
    from .block import apply_block as f
    return f(params, state, parent, block_bytes, **kw)
