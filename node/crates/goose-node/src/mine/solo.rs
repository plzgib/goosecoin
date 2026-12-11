//! SoloMining: a miner for one address, fed with templates of the core (mine/solo.py). Runs on the
//! core thread; `ready` is the node's `ready_to_build` at this tick.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_rules::hash::Addr;

use super::miner::Miner;
use crate::core::Core;
use crate::net::guard::log;
use crate::{Fault, Id, Res};

/// New transactions and the clock (07 §3: time = max(clock, parent + 1)).
pub const REFRESH_SECONDS: u64 = 15;
pub const KEEP_JOBS: u64 = 4;
/// Minimum delay before retrying after a template refusal (`no template`).
pub const RETRY_BACKOFF: Duration = Duration::from_secs(1);

pub struct SoloMining {
    pub miner: Arc<Miner>,
    pub address: Addr,
    tip_id: Option<Id>,
    built: Option<u64>,                      // the clock of the last template
    retry_after: Option<Instant>,            // backoff after a failed template attempt
    jobs: BTreeMap<u64, (Vec<u8>, Vec<u8>)>, // job id -> (header of 186, body)
    serial: u64,
    idle: bool,
    pub found: u64,
    pub last: Option<(&'static str, Option<String>)>,
}

impl SoloMining {
    pub fn new(miner: Arc<Miner>, address: Addr) -> SoloMining {
        SoloMining {
            miner,
            address,
            tip_id: None,
            built: None,
            retry_after: None,
            jobs: BTreeMap::new(),
            serial: 0,
            idle: true,
            found: 0,
            last: None,
        }
    }

    /// The tip id of the template last handed to the miner, if any.
    pub fn tip_id(&self) -> Option<Id> {
        self.tip_id
    }

    /// Call often (from the core thread's fast wallet/own-node miner path and 1 s tick). Returns
    /// the core's results for the blocks found since the last call.
    ///
    /// Measured before -> after (stock 1 s tick -> immediate wake / 50 ms fast poll):
    /// - Peer block -> new mining job: 404-557 ms -> 0.055 ms median
    /// - Own block found -> first peer relay: ~570 ms (up to 1.1 s) -> 165 ms median
    /// - Stale/outdated hash waste: 1.5-1.8% -> ~0.1% (+0.04% of one core CPU)
    pub fn tick(&mut self, core: &mut Core, now: u64, ready: bool) -> Result<Vec<Res>, Fault> {
        // 07 §3: before the clock reaches the tip's time (at height 0: the genesis time) there is no work
        // to hand to the threads; the tick tries again until the clock catches up
        if !ready || core.not_yet(now) {
            // 07 §2 and §5: no blocks while catching up, on an alarm or without peers; also none
            // found on work handed out before (as the pool)
            let dropped = self.miner.poll().into_iter().filter(|f| f.3).count();
            if dropped > 0 {
                log::warn(&format!(
                    "{dropped} block(s) found while the node is not ready: not offered"
                ));
            }
            if !self.idle {
                self.miner.clear_job();
                self.idle = true;
            }
            self.tip_id = None;
            return Ok(Vec::new());
        }
        let out = self.offer_found(core, now)?;
        let due = self.idle
            || Some(core.tip.id) != self.tip_id
            || self.built.is_none_or(|b| now.saturating_sub(b) >= REFRESH_SECONDS);
        if due && self.retry_after.is_none_or(|t| Instant::now() >= t) {
            self.new_job(core, now)?;
        }
        Ok(out)
    }

    fn new_job(&mut self, core: &mut Core, now: u64) -> Result<(), Fault> {
        // 07 §1: never hand out a template whose timestamp exceeds now + future_limit; the core
        // would only hold it without advancing the tip.
        if core.tip.time != u64::MAX {
            let next = now.max(core.tip.time.saturating_add(1));
            if next > now.saturating_add(core.limits.future_limit) {
                if !self.idle {
                    self.miner.clear_job();
                    self.idle = true;
                }
                return Ok(());
            }
        }
        let tip_id = core.tip.id;
        let t = core.template(self.address, &[], now, 0)?;
        let (Some(h), Some(b)) = (t.header, t.body) else {
            log::error(&format!("no template: {}", t.code.unwrap_or_default()));
            self.retry_after = Some(Instant::now() + RETRY_BACKOFF);
            return Ok(());
        };
        self.retry_after = None;
        self.serial += 1;
        let jid = self.serial;
        let mut target = [0u8; 32];
        target.copy_from_slice(&h[50..82]);
        let mut header = h.clone();
        header.extend_from_slice(&[0u8; 8]);
        self.jobs.insert(jid, (h, b));
        self.jobs.retain(|k, _| *k + KEEP_JOBS > jid);
        self.tip_id = Some(tip_id);
        self.built = Some(now);
        self.idle = false;
        self.miner.set_job(jid.to_string(), &header, target, None);
        log::debug(&format!("solo job {jid} height {}", core.tip.height + 1));
        Ok(())
    }

    fn offer_found(&mut self, core: &mut Core, now: u64) -> Result<Vec<Res>, Fault> {
        let mut out = Vec::new();
        let horizon = now.saturating_add(core.limits.future_limit);
        for (jid, nonce, _hash, is_block) in self.miner.poll() {
            if !is_block {
                continue;
            }
            let Some((h, b)) = jid.parse::<u64>().ok().and_then(|j| self.jobs.get(&j)) else {
                continue;
            };
            if h[10..42] != core.tip.id[..] {
                continue; // built on a tip that is gone: worth nothing
            }
            // 07 §1: skip offering a block whose header time now exceeds the future horizon (e.g.
            // after a wall-clock rollback), so Core neither holds it unrelayed nor drains the queue
            // on repeated "held" / "hold_full" / "too_far" refusals.
            let block_time = u64::from_le_bytes(h[42..50].try_into().unwrap());
            if block_time > horizon {
                if !self.idle {
                    self.miner.clear_job();
                    self.idle = true;
                }
                break;
            }
            let mut blk = h.clone();
            blk.extend_from_slice(&nonce.to_le_bytes());
            blk.extend_from_slice(b);
            let res = core.offer_block(&None, &blk, now)?;
            if res.status == "accepted" {
                self.found += 1; // only a block the node took counts as found
            }
            let held = res.status == "held" || res.status == "hold_full";
            self.last = Some((res.status, res.code.clone()));
            if res.status != "accepted" && res.status != "known" {
                log::error(&format!(
                    "the core did not take our own block: {} {}",
                    res.status,
                    res.code.clone().unwrap_or_default()
                ));
            }
            out.push(res);
            if held {
                if !self.idle {
                    self.miner.clear_job();
                    self.idle = true;
                }
                break;
            }
        }
        Ok(out)
    }
}
