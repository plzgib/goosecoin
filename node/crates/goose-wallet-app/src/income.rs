//! What came into an account: what the chain's drips paid, worked out from `/api/account`, and the sends to
//! it, read from the blocks.
//!
//! A science vault tranche is `{gross, release}`: nothing is paid before block `release`, then a part in every
//! block over `VAULT_DRIP_BLOCKS` (rules 03). `gross` never changes while the tranche is listed, so what it
//! still holds is `gross` less what the drip has paid by now.

use goose_rules::codec::Tx;
use serde_json::{Map, Value};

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

/// The sends to `me` in the blocks above `after` up to `upto`, oldest first, and whether `me` mined one of these
/// blocks alone (a block with a split pays the split, not the miner its header names). None when they are too many or
/// could not all be read: then nothing is said of senders, so that no part of what came in is shown twice.
pub fn receipts(eyes: &Eyes<'_>, me: &[u8; 32], after: u64, upto: u64) -> Option<(Vec<Receipt>, bool)> {
    let most = if eyes.local.is_some() { DEEP } else { RECEIPT_BLOCKS };
    if upto.checked_sub(after)? > most {
        return None;
    }
    let (mut out, mut mined) = (vec![], false);
    for height in after.saturating_add(1)..=upto {
        let bytes = eyes.block_at(height)?;
        let (head, body) = crate::explorer::read(eyes.p, &bytes, Some(height)).ok()?;
        mined |= &head.miner == me && body.split.is_empty();
        for tx in &body.txs {
            match tx {
                Tx::Send(s) if &s.to == me => {
                    let id = goose_rules::codec::to_hex(&tx.txid(eyes.p));
                    // its block was replaced during this look: only the later one it is in counts
                    out.retain(|r: &Receipt| r.id != id);
                    out.push(Receipt { from: s.from, amount: s.amount, id, height });
                }
                _ => {}
            }
        }
    }
    Some((out, mined))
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

    /// What the drips paid into the balance from this snapshot to a later one, as `(goose pool, science vault)`.
    pub fn paid_until(&self, later: &Snapshot, vault_drip: u64) -> (u64, u64) {
        if later.height <= self.height {
            return (0, 0);
        }
        // the chain keeps the tranches in order: it drops the paid-out ones and adds new ones at the end
        let (mut pool, mut j) = (0u64, 0);
        for &(orig, left) in &self.vesting {
            match later.vesting.get(j) {
                Some(&(o, l)) if o == orig && l <= left => {
                    pool = pool.saturating_add(left - l);
                    j += 1;
                }
                _ => pool = pool.saturating_add(left),
            }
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
        (pool, vault)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        assert_eq!(a.paid_until(&b, 4), (2 + 3 + 1, 4));
        // a long way on: a tranche made and released since the last look counts what it has paid
        let c = snap(21, &[], &[(40, 100)]);
        let d = snap(102, &[], &[(40, 100), (12, 101)]);
        assert_eq!(c.paid_until(&d, 4), (0, 30 + 6));
        assert_eq!(b.paid_until(&a, 4), (0, 0), "an earlier block pays nothing");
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
