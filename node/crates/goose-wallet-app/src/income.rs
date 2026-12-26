//! What came into an account: what the chain's drips paid, worked out from `/api/account`, and the sends to
//! it, read from the blocks.
//!
//! A science vault tranche is `{gross, release}`: nothing is paid before block `release`, then a part in every
//! block over `VAULT_DRIP_BLOCKS` (rules 03). `gross` never changes while the tranche is listed, so what it
//! still holds is `gross` less what the drip has paid by now.

use goose_rules::codec::{self, Body, Tx};
use goose_rules::params::Params;
use serde_json::{Map, Value};

use crate::store::{Mark, Seen, OWED_BLOCKS, TRAIL};
use crate::tracker::{Eyes, DEEP};

/// The most blocks read at one look at a pool (one request each; a node allows 60 at once, and the look asks other
/// things too). The wallet's own node is read directly, with no request to count: [`DEEP`] blocks back. After a longer
/// gap what came in is one line with no sender.
pub const RECEIPT_BLOCKS: u64 = 40;

/// A send to this account, as its block has it.
#[derive(Debug)]
pub struct Receipt {
    pub from: [u8; 32],
    pub amount: u64,
    pub id: String,
    pub height: u64,
}

/// The named sends and the mining money the blocks account for.
#[derive(Default)]
pub struct Look {
    pub sends: Vec<Receipt>,
    pub payout: u64,
    pub mined: u64,
    pub linked: bool,
    /// The first block read does not follow the last look's tip.
    pub apart: bool,
}

/// How much of the trail still belongs to the chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fork {
    /// This many of the oldest marks still belong to the chain.
    At(usize),
    /// The fork went back past every mark.
    Deeper,
    /// The blocks did not settle which marks still belong.
    Unknown,
}

/// Finds where the trail still joins the chain, with at most 7 block requests.
pub fn fork(
    mut block_at: impl FnMut(u64) -> Option<Vec<u8>>, p: &Params, trail: &[Mark],
    link_from: Option<&str>, look: &Look, height: u64, tip: Option<&str>,
) -> Fork {
    let (Some(last), Some(tip)) = (trail.last().filter(|_| trail.len() <= TRAIL), tip.filter(|id| !id.is_empty())) else { return Fork::Unknown };
    let from_last = link_from == Some(last.id.as_str());
    if last.id == tip || look.linked && from_last {
        return Fork::At(trail.len());
    }
    let mut id_at = |h| {
        let bytes = block_at(h)?;
        let header = bytes.get(..p.header_len())?;
        let head = codec::Header::decode_for(header, p.header_format).ok()?;
        (head.height == h).then(|| codec::to_hex(&codec::block_id(p, header)))
    };
    let mut retry = true;
    let mut found = Fork::Deeper;
    for (i, mark) in trail.iter().enumerate().rev() {
        let id = id_at(mark.height).or_else(|| if std::mem::take(&mut retry) { id_at(mark.height) } else { None });
        let Some(id) = id else { return Fork::Unknown };
        if id == mark.id {
            if look.apart && from_last && i + 1 == trail.len() {
                return Fork::Unknown;
            }
            found = Fork::At(i + 1);
            break;
        }
    }
    if id_at(height).or_else(|| id_at(height)).as_deref() == Some(tip) { found } else { Fork::Unknown }
}

/// Account for mining already listed, including any part of the fall that can be seen in the balance.
pub fn account_for_fork(seen: &mut Seen, fork: Fork, fall: u64, height: u64, near: impl Fn(u64) -> u64) {
    let kept = match fork { Fork::At(n) => n, _ => 0 };
    let marks = seen.trail[kept..].iter().map(|m| m.mining).fold(0u64, u64::saturating_add);
    let mined = match fork {
        Fork::At(_) => {
            seen.trail.truncate(kept);
            seen.doubt = seen.doubt.saturating_add(marks.saturating_sub(fall));
            seen.owed_mined.saturating_add(marks)
        }
        _ => {
            let blocks = if fork == Fork::Deeper {
                seen.trail.clear();
                DEEP
            } else {
                for m in &mut seen.trail {
                    m.mining = 0;
                }
                OWED_BLOCKS
            };
            seen.doubt = seen.doubt.max(seen.doubt.saturating_add(marks).max(near(blocks)).saturating_sub(fall));
            seen.owed_mined.max(near(DEEP))
        }
    };
    if fall > 0 {
        seen.owe(fall, height, mined);
    }
}

pub fn base_units(amount: i128) -> u64 {
    amount.clamp(0, i128::from(u64::MAX)) as u64
}

impl Look {
    /// The mining and pool payouts the balance can cover, before taking out debts and doubt.
    pub fn counted(&self, rest: i128) -> u64 {
        self.payout.saturating_add(self.mined).min(base_units(rest))
    }

    /// What remains after named sends and drips, once the listed money is accounted for.
    pub fn after_drips(&self, rest: i128, again: u64, seen: &mut Seen) -> (u64, u64, u64) {
        let take = |from: &mut u64, limit: u64| {
            let n = (*from).min(limit);
            *from -= n;
            n
        };
        let back = again.min(base_units(rest)).min(seen.owed.saturating_sub(seen.owed_mined));
        seen.owed -= back;
        let rest = rest - i128::from(back);
        let payout = self.payout.min(base_units(rest));
        let mined = self.mined.min(base_units(rest - i128::from(payout)));
        let mut received = rest - i128::from(payout) - i128::from(mined);
        if self.linked {
            received -= received.min(i128::from(again - back));
        }
        let owed = seen.owed;
        let payout = payout - take(&mut seen.owed, payout);
        let mined = mined - take(&mut seen.owed, mined);
        seen.owed_mined = seen.owed_mined.saturating_sub(owed - seen.owed);
        let lost_payout = take(&mut seen.doubt, payout);
        let lost_mined = take(&mut seen.doubt, mined);
        (payout - lost_payout, mined - lost_mined, base_units(received + i128::from(lost_payout) + i128::from(lost_mined)))
    }
}

/// The sends to `me` above `after` up to `upto`, oldest first, and what the blocks there paid for mining.
/// Only blocks that join the two account tips can say what was mined. None when too many blocks would have
/// to be read or one could not be read: then nothing is said of senders either.
pub fn receipts(eyes: &Eyes<'_>, me: &[u8; 32], after: u64, prev: Option<&str>, upto: u64, tip: Option<&str>) -> Option<Look> {
    let most = if eyes.local.is_some() { DEEP } else { RECEIPT_BLOCKS };
    if upto.checked_sub(after)? > most {
        return None;
    }
    read_receipts(eyes.p, me, after..upto, prev, tip, |h| eyes.block_at(h))
}

fn read_receipts(
    p: &Params,
    me: &[u8; 32],
    range: std::ops::Range<u64>,
    prev: Option<&str>,
    tip: Option<&str>,
    block_at: impl Fn(u64) -> Option<Vec<u8>>,
) -> Option<Look> {
    let mut out = Look::default();
    let hash = |id: &str| -> Option<[u8; 32]> { codec::from_hex(id).ok()?.try_into().ok() };
    let tip = tip.and_then(hash);
    let prev = prev.and_then(hash);
    let mut parent = prev.filter(|_| tip.is_some());
    let after = range.start;
    let mut paying = vec![];
    for height in range.map(|h| h + 1) {
        let read = || {
            let bytes = block_at(height)?;
            let (head, body) = crate::explorer::read(p, &bytes, Some(height)).ok()?;
            Some((bytes, head, body))
        };
        let Some((bytes, head, body)) = read() else { return out.apart.then(|| Look { apart: true, ..Look::default() }) };
        if height - 1 == after {
            out.apart = prev.is_some_and(|id| id != head.prev);
        }
        if parent == Some(head.prev) {
            parent = Some(codec::block_id(p, &bytes[..p.header_len()]));
            if (body.split.is_empty() && &head.miner == me) || body.split.iter().any(|(addr, _)| addr == me) {
                paying.push((head, body.split));
            }
        } else {
            parent = None;
        }
        for tx in &body.txs {
            match tx {
                Tx::Send(s) if &s.to == me => {
                    let id = codec::to_hex(&tx.txid(p));
                    // its block was replaced during this look: only the later one it is in counts
                    out.sends.retain(|r| r.id != id);
                    out.sends.push(Receipt { from: s.from, amount: s.amount, id, height });
                }
                _ => {}
            }
        }
    }
    out.linked = tip.is_some() && parent == tip;
    if !out.linked || paying.is_empty() {
        return Some(out);
    }
    let Some(mut rewards) = Rewards::new(p) else { return Some(out) };
    for (head, split) in paying {
        let reward = rewards.at(p, head.height);
        // only the split is needed to share the reward
        let body = Body::new(split, vec![], vec![]);
        let total = if body.split.is_empty() { &mut out.mined } else { &mut out.payout };
        for (addr, amount) in goose_node::explorer::miners(p, &head, &body, reward) {
            if &addr == me {
                *total += amount;
            }
        }
    }
    Some(out)
}

/// What has been mined through `height`. A block works out its reward from the amount before it.
struct Rewards {
    height: u64,
    mined: u64,
}

impl Rewards {
    fn new(p: &Params) -> Option<Self> {
        Some(Self { height: p.genesis_height, mined: p.genesis_state().ok()?.mined })
    }

    fn at(&mut self, p: &Params, height: u64) -> u64 {
        let mut reward = 0;
        while self.height < height {
            reward = (p.max_supply - self.mined) / p.emission_k;
            if reward == 0 {
                break;
            }
            self.mined += reward;
            self.height += 1;
        }
        reward
    }
}

/// A node at `height` has not reached block `last`, where this wallet last looked: what its balance gains until
/// then was listed already. Not so when the chain cannot have come as far as `last` since the node's tip
/// (`tip_time`; twice the usual pace and a day's blocks allowed): a test network that started again, or a height
/// that was not true. Such a `last` holds nothing back, unless it is within that day's blocks of the node: then it is
/// waited for all the same.
pub fn behind(last: u64, height: Option<u64>, tip_time: Option<u64>, now: u64, block_time: u64) -> bool {
    let (Some(h), Some(t)) = (height, tip_time) else { return true };
    let most = (now.saturating_sub(t) / block_time.max(1)).saturating_mul(2).saturating_add(DEEP);
    h < last && last - h <= most
}

/// The vault tranches of an account answer, as `(gross, release)`.
pub fn tranches(account: &Map<String, Value>) -> Vec<(u64, u64)> {
    let num = |x: &Value, k: &str| x.get(k)?.as_str()?.parse::<u64>().ok();
    account
        .get("held")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(10_000)
                .filter_map(|x| Some((num(x, "gross")?, num(x, "release").unwrap_or(u64::MAX))))
                .collect()
        })
        .unwrap_or_default()
}

/// What the drip has paid of a tranche once block `h` is in the chain (the rules' own sum, invariant 4).
pub fn vault_paid(gross: u64, release: u64, h: u64, drip: u64) -> u64 {
    if h < release {
        return 0;
    }
    let blocks = (h - release).saturating_add(1).min(drip);
    (u128::from(gross) * u128::from(blocks) / u128::from(drip.max(1))) as u64
}

/// What the science vault still holds for the account at tip `h`. With no height, the whole of each tranche.
pub fn vault_held(account: &Map<String, Value>, h: Option<u64>, drip: u64) -> u64 {
    tranches(account)
        .into_iter()
        .map(|(gross, release)| gross - h.map_or(0, |h| vault_paid(gross, release, h, drip)))
        .fold(0u64, u64::saturating_add)
}

/// The account's drips as of one block: what the next look is measured from.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub height: u64,
    /// Goose pool payouts still dripping, as `(orig, left)`.
    pub vesting: Vec<(u64, u64)>,
    /// Science vault tranches, as `(gross, release)`.
    pub held: Vec<(u64, u64)>,
}

impl Snapshot {
    /// `h` is the tip the account answer belongs to.
    pub fn of(account: &Map<String, Value>, h: u64) -> Snapshot {
        let num = |x: &Value, k: &str| x.get(k)?.as_str()?.parse::<u64>().ok();
        let vesting = account
            .get("vesting")
            .and_then(Value::as_array)
            .map(|a| a.iter().take(10_000).filter_map(|x| Some((num(x, "orig")?, num(x, "left")?))).collect())
            .unwrap_or_default();
        Snapshot { height: h, vesting, held: tranches(account) }
    }

    /// What the drips paid, and whether any earlier pool tranche was taken as fully paid.
    pub fn paid_until(&self, later: &Snapshot, vault_drip: u64) -> (u64, u64, bool) {
        if later.height < self.height {
            return (0, 0, false);
        }
        // the chain keeps the tranches in order: it drops the paid-out ones and adds new ones at the end
        let (mut pool, mut j, mut went) = (0u64, 0, false);
        for &(orig, left) in &self.vesting {
            match later.vesting.get(j) {
                Some(&(o, l)) if o == orig && l <= left => {
                    pool = pool.saturating_add(left - l);
                    j += 1;
                }
                _ => {
                    pool = pool.saturating_add(left);
                    went = true;
                }
            }
        }
        if later.height == self.height {
            return (0, 0, went);
        }
        for &(orig, left) in later.vesting.iter().skip(j) {
            pool = pool.saturating_add(orig.saturating_sub(left));
        }
        // a vault tranche is known by its release block (they ascend); one that is new here counts from nothing
        let last = self.held.last().map(|x| x.1);
        let new = later.held.iter().filter(|x| last.is_none_or(|r| x.1 > r));
        let vault = self
            .held
            .iter()
            .chain(new)
            .map(|&(gross, release)| {
                vault_paid(gross, release, later.height, vault_drip)
                    .saturating_sub(vault_paid(gross, release, self.height, vault_drip))
            })
            .fold(0u64, u64::saturating_add);
        (pool, vault, went)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use goose_rules::block::{apply_after_transactions, miners_part, step_a};
    use goose_rules::codec::{Header, Send, SIG_LEN};
    use goose_rules::state::View;
    use serde_json::json;

    fn params() -> Params {
        goose_wallet::params_for("goosecoin-3-test", &[], Some(1_700_000_000)).unwrap()
    }

    fn header(p: &Params, height: u64, prev: [u8; 32], body: &Body) -> Header {
        Header {
            version: 1,
            height,
            prev,
            time: 1_700_000_030,
            target: p.start_target,
            miner: [9; 32],
            body_root: codec::body_root(p, body),
            state_root: [0; 32],
            extranonce: 0,
            nonce: 0,
        }
    }

    #[test]
    fn rewards_start_after_genesis_and_match_the_rules() {
        let p = params();
        let mut state = p.genesis_state().unwrap();
        let mut rewards = Rewards::new(&p).unwrap();
        let first = p.genesis_height + 1;
        let body = Body::new(vec![], vec![], vec![]);
        assert_eq!(rewards.at(&p, p.genesis_height), 0);
        for h in first..first + 10 {
            let plan = step_a(&p, &state, h);
            let mut view = View::new(&state);
            apply_after_transactions(&p, &mut view, &header(&p, h, [0; 32], &body), &body, &plan).unwrap();
            let reward = view.mined - state.mined;
            if h == first {
                assert_eq!(reward, (p.max_supply - state.mined) / p.emission_k);
            }
            if h != first + 1 {
                assert_eq!(rewards.at(&p, h), reward);
            }
            state = view.build();
        }
        for h in first + 10..10_000 {
            state.mined += step_a(&p, &state, h).reward;
        }
        assert_eq!(rewards.at(&p, 10_000), step_a(&p, &state, 10_000).reward);
    }

    #[test]
    fn a_linked_split_pays_three_of_seven_and_an_unlinked_one_keeps_only_its_send() {
        let p = params();
        let me = [3; 32];
        let send = Tx::Send(Send {
            from: [5; 32], to: me, amount: 70, fee: p.min_fee, nonce: 1, pk: None, sig: vec![0; SIG_LEN],
        });
        let body = Body::new(vec![(me, 3), ([7; 32], 4)], vec![], vec![send]);
        let parent = p.chain_id();
        let after = p.genesis_height;
        let mut block = header(&p, after + 1, parent, &body).encode_for(p.header_format).unwrap();
        let tip = codec::to_hex(&codec::block_id(&p, &block));
        block.extend(body.encode());
        let prev = codec::to_hex(&parent);
        let wrong = codec::to_hex(&[0; 32]);
        let read = |prev, tip| read_receipts(&p, &me, after..after + 1, prev, tip, |_| Some(block.clone())).unwrap();
        let reward = step_a(&p, &p.genesis_state().unwrap(), after + 1).reward;
        let linked = read(Some(prev.as_str()), Some(tip.as_str()));
        assert!(linked.linked);
        assert_eq!(linked.payout, miners_part(reward, p.dev_share) * 3 / 7);
        assert!(linked.payout > 0);
        assert_eq!(linked.mined, 0);
        for (prev, tip) in [
            (Some(wrong.as_str()), Some(tip.as_str())),
            (Some(prev.as_str()), Some(wrong.as_str())),
            (None, Some(tip.as_str())),
            (Some(prev.as_str()), None),
            (None, None),
        ] {
            let unlinked = read(prev, tip);
            assert!(!unlinked.linked);
            assert_eq!((unlinked.payout, unlinked.mined), (0, 0));
            assert_eq!(unlinked.sends.len(), 1);
            assert_eq!(unlinked.sends[0].amount, 70);
        }
    }

    #[test]
    fn the_vault_holds_what_the_drip_has_not_paid() {
        // a drip of 4 blocks: a tranche waiting, one half way, one on its last block
        let a = json!({"held": [{"gross": "1000", "release": "50"},
                                {"gross": "10", "release": "19"},
                                {"gross": "7", "release": "17"}]});
        let a = a.as_object().unwrap();
        assert_eq!(vault_held(a, Some(16), 4), 1017, "nothing is paid before the release");
        assert_eq!(vault_held(a, Some(17), 4), 1000 + 10 + 7 - 1, "the release block pays its part");
        assert_eq!(vault_held(a, Some(20), 4), 1000 + 5, "10 is half paid, 7 is paid out");
        assert_eq!(vault_held(a, Some(1000), 4), 0);
        assert_eq!(vault_held(a, None, 4), 1017);
    }

    #[test]
    fn a_node_is_behind_only_a_block_the_chain_can_have() {
        let now = 10_000_000;
        assert!(behind(5_000, Some(4_999), Some(now), now, 30));
        assert!(!behind(5_000, Some(5_000), Some(now), now, 30));
        // a node that starts at the first block of a chain that is 50,000 blocks old
        assert!(behind(50_000, Some(0), Some(now - 50_000 * 30), now, 30));
        // a chain that began just now, and a height no chain has: neither holds the lines back
        assert!(!behind(50_000, Some(3), Some(now), now, 30));
        assert!(!behind(1 << 39, Some(50_000), Some(now - 600), now, 30));
        // an answer without a height or a time says nothing of it
        assert!(behind(5, None, Some(now), now, 30) && behind(5, Some(4), None, now, 30));
    }

    #[test]
    fn the_two_drips_are_told_apart() {
        let snap = |h, vesting: &[(u64, u64)], held: &[(u64, u64)]| Snapshot {
            height: h,
            vesting: vesting.to_vec(),
            held: held.to_vec(),
        };
        // drip of 4 blocks. Pool: the first tranche is paid out and gone, the second pays 3, a new one has paid 1.
        // Vault: (8, 10) pays its two last parts, (40, 100) waits.
        let a = snap(11, &[(5, 2), (100, 50)], &[(8, 10), (40, 100)]);
        let b = snap(13, &[(100, 47), (9, 8)], &[(40, 100)]);
        assert_eq!(a.paid_until(&b, 4), (2 + 3 + 1, 4, true));
        // a long way on: a tranche made and released since the last look counts what it has paid
        let c = snap(21, &[], &[(40, 100)]);
        let d = snap(102, &[], &[(40, 100), (12, 101)]);
        assert_eq!(c.paid_until(&d, 4), (0, 30 + 6, false));
        assert_eq!(b.paid_until(&a, 4), (0, 0, false), "an earlier block pays nothing");
    }

    #[test]
    fn the_paid_part_is_the_sum_of_the_blocks_parts() {
        // the rules pay floor(gross*(k+1)/drip) - floor(gross*k/drip) in block release+k
        let (gross, release, drip) = (337_158_470u64, 1_560u64, 2_880u64);
        let mut paid = 0;
        for k in 0..drip {
            paid += gross * (k + 1) / drip - gross * k / drip;
            assert_eq!(vault_paid(gross, release, release + k, drip), paid);
        }
        assert_eq!(paid, gross);
        assert_eq!(vault_paid(u64::MAX, 0, u64::MAX, 8_640), u64::MAX);
    }
}
