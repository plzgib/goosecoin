//! SoloMining: a miner for one address, fed with templates of the core (mine/solo.py). Runs on the
//! core thread; `ready` is the node's `ready_to_build` at this tick.

use std::collections::BTreeMap;
use std::sync::Arc;

use goose_rules::hash::Addr;

use super::miner::Miner;
use crate::core::Core;
use crate::net::guard::log;
use crate::{Fault, Id, Res};

/// New transactions and the clock (07 §3: time = max(clock, parent + 1)).
pub const REFRESH_SECONDS: u64 = 15;
pub const KEEP_JOBS: u64 = 4;

pub struct SoloMining {
    pub miner: Arc<Miner>,
    pub address: Addr,
    tip_id: Option<Id>,
    built: Option<u64>,                      // the clock of the last template
    jobs: BTreeMap<u64, (Vec<u8>, Vec<u8>)>, // job id -> (header of 186, body)
    serial: u64,
    idle: bool,
    failed: Option<(Id, u64)>, // (tip, clock) of a template the core refused: tried again the next second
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
            jobs: BTreeMap::new(),
            serial: 0,
            failed: None,
            idle: true,
            found: 0,
            last: None,
        }
    }

    /// Call often (every second or so). Returns the core's results for the blocks found since the
    /// last call.
    pub fn tick(&mut self, core: &mut Core, now: u64, ready: bool) -> Result<Vec<Res>, Fault> {
        // 07 §3: before the clock reaches the tip's time (at height 0: the genesis time) there is no work
        // to hand to the threads; the tick tries again every second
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
        // at most one try a second for a template the core refused (the quick step runs every 50 ms)
        if due && self.failed != Some((core.tip.id, now)) {
            self.new_job(core, now)?;
        }
        Ok(out)
    }

    fn new_job(&mut self, core: &mut Core, now: u64) -> Result<(), Fault> {
        let tip_id = core.tip.id;
        let t = core.template(self.address, &[], now, 0)?;
        let (Some(h), Some(b)) = (t.header, t.body) else {
            log::error(&format!("no template: {}", t.code.unwrap_or_default()));
            self.failed = Some((tip_id, now));
            return Ok(());
        };
        self.failed = None;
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
        Ok(())
    }

    fn offer_found(&mut self, core: &mut Core, now: u64) -> Result<Vec<Res>, Fault> {
        let mut out = Vec::new();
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
            let mut blk = h.clone();
            blk.extend_from_slice(&nonce.to_le_bytes());
            blk.extend_from_slice(b);
            let res = core.offer_block(&None, &blk, now)?;
            if res.status == "accepted" {
                self.found += 1; // only a block the node took counts as found
            }
            self.last = Some((res.status, res.code.clone()));
            if res.status != "accepted" && res.status != "known" {
                log::error(&format!(
                    "the core did not take our own block: {} {}",
                    res.status,
                    res.code.clone().unwrap_or_default()
                ));
            }
            out.push(res);
        }
        Ok(out)
    }
}
