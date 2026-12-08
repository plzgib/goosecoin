//! The numbers of `GET /api/stats` (Rust node addition, INTERFACE §3): what the best chain did today
//! (UTC day so far), read from the blocks and the tip's state. Nothing here changes a rule.

use std::collections::HashSet;

use goose_rules::block::{decode_block, fee_parts};
use goose_rules::codec::Tx;
use goose_rules::hash::{Addr, BURN};

use crate::core::Core;
use crate::Fault;

pub const DAY: u64 = 86_400;

/// The most blocks one answer reads (a day is 2,880 blocks of 30 s; this leaves room for a faster chain).
pub const MAX_BLOCKS: u64 = 10_000;

/// The most bytes of blocks one answer reads: the scan runs on the core thread, so it is bounded by
/// bytes, not only by blocks (a block body can be large). A day that does not fit is `complete: false`.
pub const MAX_BYTES: usize = 64 << 20;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ChainDay {
    pub blocks: u64,
    pub txs: u64,
    pub sent: u128,
    pub fees: u128,
    pub burned: u128, // the burned part of the fees and what was sent to the burn address
    pub active: u64,  // addresses that sent or received a transaction
    pub complete: bool,
}

/// Reads the best chain from the tip back to the start of the UTC day of `now`.
pub fn day(core: &Core, now: u64) -> Result<ChainDay, Fault> {
    let start = now - now % DAY;
    let mut d = ChainDay { complete: true, ..ChainDay::default() };
    let mut seen: HashSet<Addr> = HashSet::new();
    let mut h = core.tip.height;
    let mut bytes = 0usize;
    while h > core.g0 {
        if d.blocks >= MAX_BLOCKS || bytes > MAX_BYTES {
            d.complete = false;
            break;
        }
        let Some(id) = core.id_at(h)? else { break };
        let Some(raw) = core.block(&id)? else {
            d.complete = false; // a body that was dropped: the day is not whole
            break;
        };
        bytes += raw.len();
        let Ok((hdr, body)) = decode_block(&core.params, &raw) else {
            return Err(Fault(format!("the block at height {h} cannot be read")));
        };
        if hdr.time < start {
            break;
        }
        d.blocks += 1;
        for tx in &body.txs {
            if let Tx::Send(s) = tx {
                d.txs += 1;
                d.sent += s.amount as u128;
                d.fees += s.fee as u128;
                d.burned += fee_parts(s.fee, core.params.dev_share).2 as u128;
                if s.to == BURN {
                    d.burned += s.amount as u128;
                }
                seen.insert(s.from);
                seen.insert(s.to);
            }
        }
        h -= 1;
    }
    seen.remove(&BURN);
    d.active = seen.len() as u64;
    Ok(d)
}
