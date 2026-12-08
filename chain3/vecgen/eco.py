"""Economy chains: long scripted chains of small blocks on deep first states, driven by intended events, with an
observer that counts what really happened (the "covers" of each chain). A chain whose required counts are not
reached stops the generator."""
import bisect
import random
from array import array
from collections import Counter

from . import nets as N
from .scn import Scn
from goose3.block import apply_block_ex
from goose3.chain import make_snapshot, admin_wallet
from goose3.codec import Send
from goose3.params import BURN, POOL, VAULT
from goose3.state import State

U64 = 2**64 - 1


def ceil_div(a, b):
    return -(-a // b)


# ---------------------------------------------------------------- the first state

def eco_params(h0, oracle="public3", **over):
    from goose3.params import params_for_test
    kw = dict(N.SHORT)
    kw.update(over)
    o = N.oracle_set(oracle)
    p = params_for_test(GENESIS_HEIGHT=h0, VERSION_SCHEDULE=((h0, 1),), **kw)
    return p.replace(ORACLE_K=o[0], ORACLE_KEYS=tuple(pk for pk, _ in o[1])), o


def first_state(p, o, cfg):
    """Twelve users on twelve wallets, locked payouts whose orig sits at the thresholds of 03 §4.3, held tranches
    of awkward sizes, the pool, the vault and the first payout's pile (08 §6.1)."""
    h0, D = p.GENESIS_HEIGHT, p.DAY_BLOCKS
    team = p.SCI_TEAM
    W = [N.wallet(i) for i in range(16)]
    a = {}
    fund = cfg.get("fund", 10**11)
    presence_n = {0: 0, 1: 1, 2: 3, 3: D, 4: 2, 5: 0, 6: 1, 7: 3, 8: D, 9: 0, 10: 1, 11: 2}
    orig_for = {}
    for n in (0, 1, 3, D):
        c = ceil_div(5 * D * D, D + 4 * n)
        orig_for[n] = [1, 2, max(1, c - 1), c, c + 1, 10**6]
    for i in range(12):
        n = presence_n[i]
        pres = list(range(h0 - n + 1, h0 + 1)) if n else []
        key = presence_n[i]
        origs = orig_for.get(key, [1, 3])
        vest = [(o_, o_) for o_ in origs[(i % 3)::3] + [origs[-1]]] if i < 10 else []
        a[W[i].addr] = N.acc(balance=fund + 1_000 * i + i, presence=pres, vesting=vest)
    # held tranches: gross 1, 99, 100, 101 and large, releasing in the first blocks
    grosses = cfg.get("grosses", [1, 99, 100, 101, 123_457, 10**9])
    for j, g in enumerate(grosses):
        w_ = W[(j % 6) + 0]
        ac = a[w_.addr]
        ac.held = array("Q", list(ac.held) + [g, h0 + 1 + j + 4 * (j // 6)])
    a[W[12].addr] = N.acc(balance=777)
    a[W[13].addr] = N.acc(balance=cfg.get("w13", 1))
    a[W[14].addr] = N.acc(balance=50_000)
    a[POOL] = N.acc(balance=cfg.get("pool", 3_000_003))
    a[VAULT] = N.acc(balance=cfg.get("vault", 5_000_007))
    # a vault tranche that releases early
    a[W[10].addr].held = array("Q", [7_000, h0 + 3])
    users = []
    sat = cfg.get("elig_saturated")
    for i in range(12):
        elig = 1_000 * (i + 1)
        if sat and i == 2:
            elig = U64 - 500
        users.append(N.mkuser(i + 1, W[i].addr, since=h0 - 60, elig=elig, booked=[(max(0, h0 - 3 * D - i), elig - 100 - 10 * (i % 3)), (h0 - 2 - (i % 4), elig)],
                              milli=10_000 * (i + 1), team=team if i != 9 else 0, at=h0 - 2))
    pile = cfg.get("pile", (255, 0, 0))
    if cfg.get("mined_gap") is not None:
        # a rich account makes the supply almost reach MAX_SUPPLY
        st0 = N.first_state(p, o, a, users, h0, pile=pile)
        gap = cfg["mined_gap"]
        take = p.MAX_SUPPLY - gap - st0.mined
        a[W[15].addr] = N.acc(balance=take)
    return N.first_state(p, o, a, users, h0, pile=pile), W


# ---------------------------------------------------------------- the chain and its observer

class Eco:
    def __init__(self, w, net, name, seed, note):
        self.S = Scn(w, net, name)
        self.S.note = note
        self.p = net.p
        self.w = w
        self.rng = random.Random(seed)
        self.cov = Counter()
        self.W = net.wallets
        self.T = admin_wallet()
        self.keys = net.oracle[1]
        self.name = name

    @property
    def chain(self):
        return self.S.chain

    @property
    def state(self):
        return self.S.chain.state

    @property
    def h(self):
        return self.S.chain.headers.tip_height

    def count(self, k, n=1):
        self.cov[k] += n

    def step(self, miner=None, split=(), snapshots=(), txs=(), time=None):
        S, ch, p = self.S, self.S.chain, self.p
        miner = miner or self.W[0].addr
        blk = ch.build(miner, split=split, snapshots=snapshots, txs=txs, time=time)
        old = ch.state
        tr = {}
        ns, hdr, bid = apply_block_ex(p, old, ch.headers, blk, trace=tr)
        from goose3 import codec
        body = codec.frame_body(p, hdr.version, blk[194:])
        self.observe(old, ns, hdr, body, tr)
        from goose3 import invariants
        invariants.check_block(p, old, tr)
        invariants.check_state(p, ns, hdr.height)
        ch.state = ns
        ch.headers.append_header(hdr, bid)
        ch.blocks.append(blk)
        S.blocks.append(blk)
        S.states[ch.headers.tip_height] = (ns, ch.headers.copy())
        return blk

    # ---- what happened
    def observe(self, P, N_, hdr, body, tr):
        p, h, c = self.p, hdr.height, self.cov
        D, team = p.DAY_BLOCKS, p.SCI_TEAM
        members = body.split if body.split else [(hdr.miner, 1)]
        k = len(members)
        c["split_" + (str(k) if k in (1, 2, 3, 7) else ("many" if k > 7 else str(k)))] += 1
        if not body.split:
            c["split_empty_miner_only"] += 1
        else:
            c["miner_in_split" if any(a == hdr.miner for a, _ in members) else "miner_not_in_split"] += 1
        reward = tr["reward"]
        rest = reward - (reward // 100 if p.DEV_SHARE else 0)   # 1% to the dev wallet first (g, 2026-12-02)
        mt = rest // 5                       # 20% of the rest to the miners
        Wt = sum(x for _, x in members)
        paid = 0
        for a, x in members:
            sh = mt * x // Wt
            paid += sh
            if x > 0 and sh == 0 and mt > 0:
                c["miner_share_rounds_to_zero"] += 1
        if mt - paid > 0:
            c["dust_to_vault"] += 1
        ws = [x for _, x in members]
        if 1 in ws and p.MAX_WEIGHT in ws:
            c["weight_1_with_max"] += 1
        if reward == 0:
            c["reward_zero"] += 1
        elif rest // 5 == 0 and rest * 3 // 10 == 0:
            c["reward_miners_and_pool_get_0"] += 1
        elif rest // 5 == 0:
            c["reward_miners_get_0"] += 1
        # science drip
        for a in sorted(P.vest_idx):
            ac = P.get(a)
            pres = ac.presence
            n = bisect.bisect_left(pres, h) - bisect.bisect_left(pres, h - D)
            c["drip_n0" if n == 0 else "drip_n1" if n == 1 else "drip_nD" if n >= D else "drip_nfew"] += 1
            rate = D + 4 * n
            thr = ceil_div(5 * D * D, rate)
            v = ac.vesting
            for i in range(0, len(v), 2):
                orig, left = v[i], v[i + 1]
                raw = orig * rate // (5 * D * D)
                if orig == 1:
                    c["drip_orig_1"] += 1
                if orig == 2:
                    c["drip_orig_2"] += 1
                if raw == 0:
                    c["drip_min_1_forced"] += 1
                if orig == thr - 1:
                    c["drip_orig_below_threshold"] += 1
                if orig == thr:
                    c["drip_orig_at_threshold"] += 1
                if orig == thr + 1:
                    c["drip_orig_above_threshold"] += 1
                if raw > 0 and orig * rate % (5 * D * D) == 0:
                    c["drip_exact_division"] += 1
                if left <= max(1, raw):
                    c["drip_tranche_finished"] += 1
        # payout day
        W_ = p.WINDOW_BLOCKS
        if tr["payout_day"]:
            c["payout_days"] += 1
            tip = h - 1
            boundary = tip - W_ if tip >= W_ else 0
            cap, floor = p.CAP_MILLI, p.FLOOR_MILLI
            ok = 0
            for uid in P.sci.sorted_ids:
                u = P.sci.users[uid]
                b = u.booked
                k_ = bisect.bisect_right(b[0::2], boundary)
                then = b[2 * (k_ - 1) + 1] if k_ > 0 else b[1]
                raw = b[-1] - then
                if raw == floor - 1:
                    c["gain_floor_minus_1"] += 1
                if raw == floor:
                    c["gain_floor"] += 1
                if raw == floor + 1:
                    c["gain_floor_plus_1"] += 1
                if raw == cap - 1:
                    c["gain_cap_minus_1"] += 1
                if raw == cap:
                    c["gain_cap"] += 1
                if raw > cap:
                    c["gain_over_cap"] += 1
                if min(raw, cap) >= floor:
                    ok += 1
                nb = len(b) // 2
                c["bookings_1" if nb == 1 else "bookings_several"] += 1
                if any(b[2 * i] == h - W_ for i in range(nb)):
                    c["booking_exactly_at_tidy_cutoff"] += 1
                if any(b[2 * i] == boundary for i in range(nb)):
                    c["booking_exactly_at_gain_boundary"] += 1
                nu = N_.sci.users[uid]
                if len(nu.booked) < len(b):
                    c["gain_user_booking_dropped_by_tidy"] += 1
            if p.MIN_ACCOUNTS >= 2 and ok == p.MIN_ACCOUNTS - 1:
                c["accounts_one_below_min"] += 1
            if ok == p.MIN_ACCOUNTS:
                c["accounts_exactly_min"] += 1
            if ok == 0:
                c["no_account_has_gain"] += 1
            pb, vb = tr["pool_budget"], tr["vault_budget"]
            for nm, bal in (("pool", tr["pool_balance"]), ("vault", tr["vault_balance"])):
                if bal in (0, 1):
                    c[f"{nm}_balance_{bal}_on_payout_day"] += 1
            if tr["pool_paid"] and tr["pool_paid"] < pb:
                c["pool_remainder_kept"] += 1
            if tr["set_aside"] and tr["set_aside"] < vb:
                c["vault_remainder_kept"] += 1
            if tr["pool_paid"]:
                c["pool_payouts"] += 1
            if tr["set_aside"]:
                c["vault_set_asides"] += 1
            # 08 §6.1: the first payout's pile
            d0, d1 = P.sci.pile[0], N_.sci.pile[0]
            if P.sci.pile == N_.sci.pile and d0 != 0:
                c["pile_waits_on_a_day_without_gains"] += 1
            if d0 == 255 and d1 != 255:
                c["pile_taken"] += 1
            if d0 != 255 and d1 == d0 - 1:
                c["pile_part_paid"] += 1
            if d1 == 0 and d0 != 0:
                c["pile_last_part"] += 1
            if d0 == 0 and ok >= p.MIN_ACCOUNTS:
                c["pile_paid_out_payout_day"] += 1
        # vault tranches
        for a in sorted(P.held_idx):
            hl = P.get(a).held
            for i in range(0, len(hl), 2):
                g, r = hl[i], hl[i + 1]
                if r == h:
                    c["held_release_block"] += 1
                    c["gross_" + (str(g) if g in (1, 99, 100, 101) else "other")] += 1
                    c["vault_gross_divides_drip" if g % p.VAULT_DRIP_BLOCKS == 0 else "vault_gross_not_divisible"] += 1
                if r <= h and r + p.VAULT_DRIP_BLOCKS - 1 == h:
                    c["held_last_drip"] += 1
        for a, ac in N_.accounts.items():
            hl = ac.held
            rel = hl[1::2]
            if len(rel) != len(set(rel)):
                c["two_tranches_same_release"] += 1
        # sends, admin
        sends = [t for t in body.txs if t.type == 1]
        oss = [t for t in body.txs if t.type == 4]
        senders = Counter(t.sender for t in sends)
        for s, n in senders.items():
            if n > 1:
                c["second_send_same_block"] += 1
        if len(oss) >= 2:
            c["admin_nonce_shared_two_entries"] += 1
        nx = P.sci.next_oracles
        if nx is not None and nx[2] <= h:
            c["oracle_set_falls_due"] += 1
        if nx is not None and oss:
            c["second_oracle_set_while_one_waits"] += 1
        # sends
        for t in sends:
            c["sends"] += 1
            if t.to == POOL:
                c["send_to_pool"] += 1
            if t.to == BURN:
                c["send_to_burn"] += 1
            if senders[t.sender] == 1 and N_.get(t.sender).balance == 0:
                c["send_whole_balance"] += 1
        # snapshots
        if body.snapshots:
            sn = body.snapshots[0]
            c["snapshots"] += 1
            cap = p.CAP_MILLI
            for uid, milli, tm in sn.entries:
                u = P.sci.users.get(uid)
                if u is None:
                    c["snapshot_first_listing"] += 1
                    continue
                if milli > u.milli:
                    c["snapshot_raise"] += 1
                    d = milli - u.milli
                    if u.team == team and tm == team:
                        c["rise_cut_at_cap" if d > cap else "rise_exactly_cap" if d == cap else "rise_exactly_cap_minus_1" if d == cap - 1 else "rise_other"] += 1
                elif milli < u.milli:
                    c["snapshot_lower"] += 1
                else:
                    c["snapshot_unchanged"] += 1
                if u.team == team and tm != team:
                    c["team_off"] += 1
                if u.team != team and tm == team:
                    c["team_back"] += 1
                if N_.sci.users[uid].elig == U64:
                    c["elig_saturated"] += 1
            for uid, a, how in sn.confirms:
                c["confirm_how_%d" % how] += 1

    def need(self, **mins):
        miss = {k: (self.cov[k], v) for k, v in mins.items() if self.cov[k] < v}
        assert not miss, f"{self.name}: not reached {miss}"

    def finish(self, keys=None):
        self.S.covers = {k: str(v) for k, v in sorted(self.cov.items())}
        self.S.finish()
