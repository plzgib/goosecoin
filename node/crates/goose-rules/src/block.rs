//! 02 and 03: every check a block must pass, in the written order, and what a valid block does to
//! the state (steps A to E). Mirrors `chain3/goose3/validity.py`, `transition.py` and `block.py`.
//!
//! [`apply_block`] checks the whole block (02), applies it (03) to a private copy, compares the
//! state root (02 §7.1), and only then hands back the new state. The state given is never changed.

use std::collections::BTreeMap;

use crate::codec::{self, Body, Header, Send, Tx};
use crate::crypto;
use crate::difficulty::HeaderChain;
use crate::errors::{ApplyError, BlockError, Code};
use crate::hash::{address_of, is_reserved, Addr, Hash, BURN, POOL, VAULT};
use crate::params::Params;
use crate::pow::{meets_target_for, pow_hash};
use crate::science;
use crate::state::{state_root, tidy_account, tidy_user, State, View};

type R<T> = Result<T, ApplyError>;

fn err<T>(code: Code) -> R<T> {
    Err(ApplyError::Block(BlockError::new(code)))
}

fn width(e: String) -> ApplyError {
    ApplyError::NodeFault(e)
}

// ---------------------------------------------------------------- 02 §2 and §3 the header

/// 02 §2 and §3. Returns the header and its id. `parent` is the chain whose tip is P.
/// `check_work` false leaves out check 3.1 (for a node that already checked this header's work).
pub fn check_header(
    p: &Params,
    block: &[u8],
    parent: &HeaderChain,
    parent_invalid: bool,
    check_work: bool,
) -> R<(Header, Hash)> {
    check_header_opts(p, block, parent, parent_invalid, check_work, false)
}

/// 02 §2.1 to §2.3, the checks that need no parent. Returns the header and its id.
pub fn check_unparented(p: &Params, block: &[u8]) -> Result<(Header, Hash), BlockError> {
    let n = p.header_len();
    if block.len() < n {
        return Err(BlockError::with(Code::ESize, format!("{} bytes", block.len())));
    }
    let hb = &block[..n];
    let hdr = Header::decode_for(hb, p.header_format).expect("a header's bytes always decode");
    if hdr.target == [0; 32] || hdr.target > p.pow_limit {
        return Err(BlockError::new(Code::ETarget));
    }
    if is_reserved(&hdr.miner) {
        return Err(BlockError::new(Code::EMiner));
    }
    Ok((hdr, codec::block_id(p, hb)))
}

/// 02 §3.1 alone, on a header that passed §2.
pub fn check_pow(p: &Params, hdr: &Header, hb: &[u8]) -> Result<(), BlockError> {
    if meets_target_for(p, &pow_hash(p, &hb[..p.header_len()]), &hdr.target) {
        Ok(())
    } else {
        Err(BlockError::new(Code::EPow))
    }
}

/// check_header with `ignore_version`: leaves out check 2.5 (E_VERSION) and nothing else. It exists
/// for the version alarm of 07 §5; a header checked this way is never accepted.
pub fn check_header_opts(
    p: &Params,
    block: &[u8],
    parent: &HeaderChain,
    parent_invalid: bool,
    check_work: bool,
    ignore_version: bool,
) -> R<(Header, Hash)> {
    // 2.1
    let n = p.header_len();
    if block.len() < n {
        return Err(BlockError::with(Code::ESize, format!("{} bytes", block.len())).into());
    }
    let hb = &block[..n];
    let hdr = Header::decode_for(hb, p.header_format).expect("a header's bytes always decode");
    // 2.2
    if hdr.target == [0; 32] || hdr.target > p.pow_limit {
        return err(Code::ETarget);
    }
    // 2.3
    if is_reserved(&hdr.miner) {
        return err(Code::EMiner);
    }
    // The parent is looked up (after 2.3). An unknown parent is a status, not a reason code.
    if parent.tip_id() != hdr.prev {
        return Err(ApplyError::UnknownParent);
    }
    if parent_invalid {
        return err(Code::EParent);
    }
    // 2.4
    if hdr.height != parent.tip_height() + 1 {
        return err(Code::EHeight);
    }
    // 2.5
    if !ignore_version && Some(hdr.version as u64) != p.version_at(hdr.height) {
        return err(Code::EVersion);
    }
    // 2.6
    if hdr.time <= parent.tip_time() {
        return err(Code::ETime);
    }
    // 2.7
    if hdr.target != parent.next_target(p) {
        return Err(BlockError::with(Code::ETarget, "target is not next_target(P)").into());
    }
    // 3.1
    if check_work && !meets_target_for(p, &pow_hash(p, hb), &hdr.target) {
        return err(Code::EPow);
    }
    Ok((hdr, codec::block_id(p, hb)))
}

// ---------------------------------------------------------------- 02 §4 the body belongs to the header

pub fn check_body(p: &Params, hdr: &Header, body_bytes: &[u8]) -> R<Body> {
    // 4.1
    if body_bytes.len() as u64 > p.max_body_bytes {
        return err(Code::EBodySize);
    }
    // 4.2
    let body = codec::frame_body(hdr.version, body_bytes).map_err(|e| BlockError::with(Code::EBody, e.0))?;
    // 4.3
    if codec::body_root(p, &body) != hdr.body_root {
        return err(Code::EBodyRoot);
    }
    Ok(body)
}

/// 02 §5: the split addresses, or the single address header.miner if the split is empty.
pub fn members_of(hdr: &Header, body: &Body) -> Vec<Addr> {
    if body.split.is_empty() {
        vec![hdr.miner]
    } else {
        body.split.iter().map(|e| e.0).collect()
    }
}

// ---------------------------------------------------------------- 02 §5 content that needs no state

pub fn check_stateless(p: &Params, body: &Body) -> R<()> {
    // 5.0
    codec::check_content(p, body).map_err(|e| BlockError::with(Code::ECanon, e.0))?;
    // 5.1
    if body.split.iter().any(|(a, _)| is_reserved(a)) {
        return err(Code::ESplit);
    }
    // 5.3, 5.4
    for tx in &body.txs {
        check_tx_stateless(p, tx)?;
    }
    // 5.7
    for sn in &body.snapshots {
        science::check_snapshot_addrs(sn)?;
    }
    Ok(())
}

/// 02 §5.4 for a send; an admin entry has no check here.
pub fn check_tx_stateless(p: &Params, tx: &Tx) -> R<()> {
    if let Tx::Send(t) = tx {
        // a
        if !(1 <= t.amount && t.amount <= p.max_supply && t.fee <= p.max_supply) {
            return err(Code::ETxAmount);
        }
        // b
        if t.fee < p.min_fee {
            return err(Code::ETxFee);
        }
        // c
        if is_reserved(&t.from) || (is_reserved(&t.to) && t.to != POOL && t.to != BURN) || t.from == t.to {
            return err(Code::ETxAddr);
        }
        // d
        if t.nonce == 0 && address_of(t.pk.as_deref().unwrap_or(&[])) != t.from {
            return err(Code::ETxKey);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- 02 §6 content against the state

/// 02 §6.1 to §6.8 against S and the running view, which starts as S and is changed by each
/// transaction that passes, exactly as in 03 §3 (step B), before the next one is checked.
pub fn check_against_state(
    p: &Params,
    hdr: &Header,
    body: &Body,
    s: &State,
    view: &mut View,
    verify_sigs: bool,
) -> R<()> {
    let h = hdr.height;
    // 6.1
    let new = members_of(hdr, body).iter().filter(|a| !s.contains(a)).count();
    if new as u64 > p.max_new_members {
        return err(Code::ENewMembers);
    }
    // 6.3
    for tx in &body.txs {
        check_and_apply_tx(p, tx, h, view, verify_sigs)?;
    }
    // 6.8: the snapshot, against S and not against the running view
    for sn in &body.snapshots {
        science::check_snapshot(p, s, sn, h, hdr.time, verify_sigs)?;
    }
    Ok(())
}

/// 02 §6.4 and §6.7 for one transaction, against the running view; one that passes is applied (03 §3).
pub fn check_and_apply_tx(p: &Params, tx: &Tx, _h: u64, view: &mut View, verify_sigs: bool) -> R<()> {
    match tx {
        Tx::Send(t) => {
            let acc = view.get(&t.from);
            // 6.4 a
            if t.nonce != acc.nonce {
                return err(Code::ETxNonce);
            }
            // 6.4 b: the balance covers amount + fee
            if (acc.balance as u128) < t.amount as u128 + t.fee as u128 {
                return err(Code::ETxFunds);
            }
            // 6.4 c
            if verify_sigs {
                let pk: &[u8] = if t.nonce == 0 {
                    t.pk.as_deref().unwrap_or(&[])
                } else {
                    match &acc.pk {
                        Some(pk) => pk,
                        None => {
                            return Err(ApplyError::NodeFault(
                                "no public key for an address with nonce > 0".into(),
                            ))
                        }
                    }
                };
                let mut msg = p.chain_id().to_vec();
                msg.extend_from_slice(&t.core());
                if !crypto::verify(pk, &msg, &p.ctx_tx, &t.sig) {
                    return err(Code::ETxSig);
                }
            }
            apply_send(p, view, t)
        }
        Tx::OracleSet(o) => {
            // 6.7 a
            if o.n != view.admin_nonce {
                return err(Code::EAdminNonce);
            }
            // 6.7 b: signed by ADMIN_PK (06 §1)
            if verify_sigs {
                let mut msg = p.chain_id().to_vec();
                msg.extend_from_slice(&tx.core());
                if !crypto::verify(&p.admin_pk, &msg, &p.ctx_admin, &o.sig) {
                    return err(Code::EAdminSig);
                }
            }
            // 03 §3.5: its effect is step D
            view.admin_nonce += 1;
            Ok(())
        }
    }
}

/// 03 §3.1: the fee split 40% goose pool, 30% dev wallet, 30% burned (g, 2026-12-02), as
/// (pool, dev, burn). The goose pool takes what rounding leaves.
///
/// With DEV_SHARE 0 (`dev_share` false: goosecoin-main, g 2026-12-08) the dev part is 0 and the goose pool has 70%.
pub fn fee_parts(fee: u64, dev_share: bool) -> (u64, u64, u64) {
    let dev = if dev_share { fee * 3 / 10 } else { 0 };
    let burn = fee * 3 / 10;
    (fee - dev - burn, dev, burn)
}

/// 03 §4.1: the dev wallet's part of a block reward: 1% off the top, or 0 with DEV_SHARE 0 (goosecoin-main).
pub fn dev_part(reward: u64, dev_share: bool) -> u64 {
    if dev_share {
        reward / 100
    } else {
        0
    }
}

/// 03 §4.1: what the miners of a block share: 20% of the reward after the dev wallet's part.
pub fn miners_part(reward: u64, dev_share: bool) -> u64 {
    (reward - dev_part(reward, dev_share)) / 5
}

/// 03 §3.1. The caller has checked the send (02 §6.4).
pub fn apply_send(p: &Params, view: &mut View, t: &Send) -> R<()> {
    let a = view.mut_acc(&t.from);
    a.balance -= t.amount + t.fee;
    a.nonce += 1;
    if t.nonce == 0 {
        a.pk = t.pk.as_deref().map(|k| k.into());
    }
    view.mut_acc(&t.to).add_balance(t.amount).map_err(width)?;
    let (pool, dev, burn) = fee_parts(t.fee, p.dev_share);
    for (addr, amt) in [(POOL, pool), (p.dev_addr, dev), (BURN, burn)] {
        if amt > 0 {
            view.mut_acc(&addr).add_balance(amt).map_err(width)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- 03 §2 step A

/// The amounts that step A fixes from S (03 §2), and the pile after the update of 08 §6.1.
#[derive(Debug, Default)]
pub struct Plan {
    pub reward: u64,
    pub payout_day: bool,
    pub pool_list: Vec<(Addr, u64)>,
    pub vault_list: Vec<(Addr, u64)>,
    pub pool_budget: u64,
    pub vault_budget: u64,
    pub pile: (u8, u64, u64),
}

/// 08 §6.1, at the start of a payout day with gains: (new pile, locked_pool, locked_vault).
pub fn spread(p: &Params, pile: (u8, u64, u64), pool_balance: u64, vault_balance: u64) -> ((u8, u64, u64), u64, u64) {
    let (mut days, mut pool, mut vault) = pile;
    if days == 255 {
        days = p.spread_days as u8;
        pool = pool_balance;
        vault = vault_balance;
    }
    let (lp, lv);
    if 1 <= days as u64 && days as u64 <= p.spread_days {
        lp = (pool as u128 * (days as u128 - 1) / p.spread_days as u128) as u64;
        lv = (vault as u128 * (days as u128 - 1) / p.spread_days as u128) as u64;
        days -= 1;
    } else {
        lp = 0;
        lv = 0;
    }
    ((days, pool, vault), lp, lv)
}

/// 03 §2. Reads only S.
pub fn step_a(p: &Params, s: &State, h: u64) -> Plan {
    let mut plan = Plan {
        reward: (p.max_supply - s.mined) / p.emission_k,
        payout_day: h.is_multiple_of(p.day_blocks),
        pile: s.sci.pile,
        ..Plan::default()
    };
    if !plan.payout_day {
        return plan;
    }
    // 2.3
    let gains = science::gains(p, s, h);
    if gains.is_empty() {
        return plan; // no gains today: the pile waits
    }
    let total: u128 = gains.values().map(|&g| g as u128).sum();
    // 2.4: the pile is updated first, from S (08 §6.1)
    let (pile, lp, lv) = spread(p, s.sci.pile, s.balance(&POOL), s.balance(&VAULT));
    plan.pile = pile;
    plan.pool_budget = s.balance(&POOL) - lp;
    plan.vault_budget = s.balance(&VAULT) - lv;
    for (a, g) in &gains {
        let share = (plan.pool_budget as u128 * *g as u128 / total) as u64;
        if share > 0 {
            plan.pool_list.push((*a, share));
        }
    }
    // 2.5
    for (a, g) in &gains {
        let amt = (plan.vault_budget as u128 * *g as u128 / total) as u64;
        if amt > 0 {
            plan.vault_list.push((*a, amt));
        }
    }
    plan
}

// ---------------------------------------------------------------- 03 §4 steps C to E

/// What one block did, in the order of 03 (for tools and the invariant of 03 §5 item 6).
#[derive(Debug, Default)]
pub struct Trace {
    pub reward: u64,
    pub dev_part: u64,
    pub miners_total: u64,
    pub pool_part: u64,
    pub pool_balance: u64,
    pub vault_balance: u64,
    pub pool_budget: u64,
    pub vault_budget: u64,
    pub pool_paid: u64,
    pub set_aside: u64,
    pub payout_day: bool,
}

/// Steps C1 to E, after the transactions (step B) have been applied to `view`.
pub fn apply_after_transactions(p: &Params, view: &mut View, hdr: &Header, body: &Body, plan: &Plan) -> R<Trace> {
    let h = hdr.height;
    let s = view.base;
    let d = p.day_blocks;

    // C1 reward
    let members: Vec<(Addr, u32)> = if body.split.is_empty() {
        vec![(hdr.miner, 1)]
    } else {
        body.split.clone()
    };
    let w_total: u128 = members.iter().map(|m| m.1 as u128).sum();
    // 1% to the dev wallet, off the top (g, 2026-12-02); none with DEV_SHARE 0 (goosecoin-main, g 2026-12-08)
    let dev_part = dev_part(plan.reward, p.dev_share);
    let rest = plan.reward - dev_part;
    let miners_total = rest / 5; // 20% of the rest to the miners
    let mut paid = 0u64;
    for (a, w) in &members {
        let amt = (miners_total as u128 * *w as u128 / w_total) as u64;
        if amt > 0 {
            view.mut_acc(a).add_balance(amt).map_err(width)?;
            paid += amt;
        }
    }
    let pool_part = rest * 3 / 10; // 30% of the rest to the goose pool; the vault gets what is left
    if dev_part > 0 {
        view.mut_acc(&p.dev_addr).add_balance(dev_part).map_err(width)?;
    }
    view.mut_acc(&POOL).add_balance(pool_part).map_err(width)?;
    view.mut_acc(&VAULT)
        .add_balance(rest - pool_part - paid)
        .map_err(width)?;
    view.mined = view
        .mined
        .checked_add(plan.reward)
        .ok_or_else(|| width("mined over u64".into()))?;

    // C2 the goose pool pays out
    let pool_paid: u64 = plan.pool_list.iter().map(|x| x.1).sum();
    if !plan.pool_list.is_empty() {
        view.mut_acc(&POOL).balance -= pool_paid;
    }

    // C3 science drip (tranches that exist in S; this block's new ones start next block)
    for (a, base_acc) in s.dripping() {
        if base_acc.vesting.is_empty() {
            continue;
        }
        let acc = view.get(a);
        if acc.vesting.is_empty() {
            continue;
        }
        // n = number of presence heights q with q < h and q + D >= h
        let lo = acc.presence.partition_point(|&q| q < h.saturating_sub(d));
        let hi = acc.presence.partition_point(|&q| q < h);
        let n = (hi - lo) as u128;
        let rate = d as u128 + 4 * n;
        let mut got = 0u64;
        let mut out = Vec::with_capacity(acc.vesting.len());
        for &(orig, left) in &acc.vesting {
            let take = std::cmp::min(
                left as u128,
                std::cmp::max(1, orig as u128 * rate / (5 * d as u128 * d as u128)),
            ) as u64;
            let left = left - take;
            got += take;
            if left > 0 {
                out.push((orig, left));
            }
        }
        let w = view.mut_acc(a);
        w.vesting = out;
        if got > 0 {
            w.add_balance(got).map_err(width)?;
        }
    }

    // C4 new pool tranches
    for (a, amount) in &plan.pool_list {
        view.mut_acc(a).vesting.push((*amount, *amount));
    }

    // C5 presence
    for (a, _) in &members {
        view.mut_acc(a).presence.push(h);
    }

    // C6 a waiting oracle set, and a waiting admin key, fall due
    science::falls_due(view, h);

    // C7 science records: the snapshot, then the bookings
    if let Some(sn) = body.snapshot() {
        science::apply_snapshot(p, view, sn, h);
    }
    let member_addrs: Vec<Addr> = members.iter().map(|m| m.0).collect();
    science::book(view, &member_addrs, h);

    // C8 vault drip
    let drip = p.vault_drip_blocks as u128;
    for (a, base_acc) in s.dripping() {
        if base_acc.held.is_empty() {
            continue;
        }
        let held = &view.get(a).held;
        if held.is_empty() {
            continue;
        }
        let mut add = 0u64;
        let mut keep: Vec<(u64, u64)> = Vec::with_capacity(held.len());
        let mut changed = false;
        for (i, &(gross, release)) in held.iter().enumerate() {
            if release > h {
                // tranches are appended one per payout day with release = day + HOLD_BLOCKS, so
                // `release` ascends (invariant 9) and every later tranche is also still waiting
                keep.extend_from_slice(&held[i..]);
                break;
            }
            let k = (h - release) as u128;
            let done = if k >= drip {
                true // due(t, h) == due(t, h - 1) == gross: pays nothing more
            } else {
                let due_h = gross as u128 * (k + 1) / drip;
                add += (due_h - gross as u128 * k / drip) as u64;
                due_h == gross as u128
            };
            if done {
                changed = true; // removed when due(t, h) == gross (03 §4.8)
            } else {
                keep.push((gross, release));
            }
        }
        if changed || add > 0 {
            let w = view.mut_acc(a);
            if changed {
                w.held = keep;
            }
            if add > 0 {
                w.add_balance(add).map_err(width)?;
            }
        }
    }

    // C9 vault set-aside
    let set_aside: u64 = plan.vault_list.iter().map(|x| x.1).sum();
    if !plan.vault_list.is_empty() {
        view.mut_acc(&VAULT).balance -= set_aside;
        for (a, amount) in &plan.vault_list {
            view.mut_acc(a).held.push((*amount, h + p.hold_blocks));
        }
    }

    // D admin entries take effect: the oracle sets and the admin key (no blacklist, g 2026-12-02)
    science::apply_admin_entries(p, view, body, h);
    view.sci.pile = plan.pile; // 08 §6.1: the pile as step A left it

    // E daily tidy-up (05 §2). An address whose last non-default list is emptied leaves the state.
    if plan.payout_day {
        let mut tidied: BTreeMap<Addr, crate::state::Account> = BTreeMap::new();
        for (a, acc) in s.accounts() {
            if view.touched.contains_key(a) {
                continue;
            }
            if let Some(w) = tidy_account(p, acc, h) {
                tidied.insert(*a, w);
            }
        }
        for acc in view.touched.values_mut() {
            if let Some(w) = tidy_account(p, acc, h) {
                *acc = w;
            }
        }
        view.touched.extend(tidied);
        for (&id, pr) in &s.sci.projs {
            let pv = view.sci.proj(id);
            for (uid, _) in pr.users() {
                let u = pv.user(uid).expect("a user of S is in the view");
                if let Some(w) = tidy_user(p, u, h) {
                    pv.touched.insert(uid, w);
                }
            }
        }
    }

    Ok(Trace {
        reward: plan.reward,
        dev_part,
        miners_total,
        pool_part,
        pool_balance: s.balance(&POOL),
        vault_balance: s.balance(&VAULT),
        pool_budget: plan.pool_budget,
        vault_budget: plan.vault_budget,
        pool_paid,
        set_aside,
        payout_day: plan.payout_day,
    })
}

/// Checks 02 §5 and §6 and applies 03, without the header, work, body-root and state-root checks.
pub fn compute_next_state(p: &Params, s: &State, hdr: &Header, body: &Body, verify_sigs: bool) -> R<(State, Trace)> {
    check_stateless(p, body)?;
    // 01 §9: the first block of a version with a one-time change reads S' wherever the text says S
    let s = p.state_for_block(s, hdr.height);
    let s: &State = &s;
    let mut view = View::new(s);
    check_against_state(p, hdr, body, s, &mut view, verify_sigs)?;
    let plan = step_a(p, s, hdr.height);
    let trace = apply_after_transactions(p, &mut view, hdr, body, &plan)?;
    Ok((view.build(), trace))
}

/// How a block is offered (02 §2: what the node knows of its parent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentIs {
    /// The parent is fully checked and `state` is the state after it.
    Known,
    /// The parent's header passed 02 §2 and §3, but the parent is not fully checked.
    Pending,
    /// The parent is known to be invalid.
    Invalid,
}

/// The outcome of a valid block.
pub struct Applied {
    pub state: State,
    pub header: Header,
    pub block_id: Hash,
    pub trace: Trace,
}

/// The whole check of a block (02) and its transition (03). On a state root mismatch the error is
/// E_STATE_ROOT and `expected_root` (when asked for) holds the root the header should have carried.
pub fn apply_block_ex(
    p: &Params,
    state: &State,
    parent: &HeaderChain,
    block: &[u8],
    parent_is: ParentIs,
    pow_checked: bool,
    expected_root: Option<&mut Option<Hash>>,
) -> R<Applied> {
    // 02 §2 and §3
    let (hdr, bid) = check_header(p, block, parent, parent_is == ParentIs::Invalid, !pow_checked)?;
    // 02 §4
    let body = check_body(p, &hdr, &block[p.header_len()..])?;
    // 02 §5 (5.0 first)
    check_stateless(p, &body)?;
    if parent_is == ParentIs::Pending {
        return Err(ApplyError::PendingParent);
    }
    // 01 §9: the first block of a version with a one-time change reads S' wherever the text says S
    let state = p.state_for_block(state, hdr.height);
    let state: &State = &state;
    // 02 §6, with step B applied to the running view as each transaction passes; then A, C to E
    let mut view = View::new(state);
    check_against_state(p, &hdr, &body, state, &mut view, true)?;
    let plan = step_a(p, state, hdr.height);
    let trace = apply_after_transactions(p, &mut view, &hdr, &body, &plan)?;
    let new_state = view.build();
    // 02 §7.1
    let root = state_root(p, &new_state);
    if root != hdr.state_root {
        if let Some(e) = expected_root {
            *e = Some(root);
        }
        return err(Code::EStateRoot);
    }
    Ok(Applied {
        state: new_state,
        header: hdr,
        block_id: bid,
        trace,
    })
}

/// 07 §3: the state after a block being made, every check of 02 but the work (3.1) and the state
/// root (7.1). The body's bytes are written here from its lists, so a producer that changed them
/// after taking the body root gets E_BODY_ROOT.
pub fn template_state(p: &Params, state: &State, parent: &HeaderChain, hdr: &Header, body: &Body) -> R<State> {
    // 01 §5: a header that cannot be written in this network's format is not a template for it
    let hb = hdr
        .encode_for(p.header_format)
        .map_err(|e| BlockError::with(Code::ESize, e.0))?;
    check_header(p, &hb, parent, false, false)?;
    let fresh = Body::new(body.split.clone(), body.snapshots.clone(), body.txs.clone());
    let body = check_body(p, hdr, &fresh.encode())?;
    Ok(compute_next_state(p, state, hdr, &body, true)?.0)
}

/// Header and body of a block known to be well formed (no check of 02 is made).
pub fn decode_block(p: &Params, block: &[u8]) -> Result<(Header, Body), crate::errors::CodecError> {
    let n = p.header_len();
    if block.len() < n {
        return Err(crate::errors::CodecError("shorter than a header"));
    }
    let hdr = Header::decode_for(&block[..n], p.header_format)?;
    let body = codec::decode_body(p, hdr.version, &block[n..])?;
    Ok((hdr, body))
}

/// apply_block(params, state, parent, block bytes) returns the new state.
pub fn apply_block(p: &Params, state: &State, parent: &HeaderChain, block: &[u8]) -> R<State> {
    apply_block_ex(p, state, parent, block, ParentIs::Known, false, None).map(|a| a.state)
}
