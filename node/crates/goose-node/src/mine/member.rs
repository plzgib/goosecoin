//! PoolMember: a node that mines for a pool, without sockets (mine/member.py).
//!
//! The network part asks `actions` what to send, sends it, and gives the pool's answer to `answer`.
//! The member holds a sign-in that the wallet signed (INTERFACE §5 `/local/pool`); the node never
//! signs. What the pool sends is checked before any work is spent on it: a header of 194 bytes
//! whose `prev` is the node's own tip or one block ahead of it, a target that the node's own header
//! chain demands for that parent when it knows the parent, and a share target that is not harder
//! than the pool's rule allows (07 §6, INTERFACE §4: share = 1/64 of the work).

use std::collections::HashMap;
use std::sync::Arc;

use goose_rules::bigint::U512;
use goose_rules::hash::{Addr, Hash};
use goose_rules::params::Params;

use super::miner::Miner;
use crate::core::Core;
use crate::net::guard::log;
use crate::{Fault, Id};

pub const REFRESH_SECONDS: u64 = 15; // new work this often, and at once when the node's own tip changes
pub const EXPIRY_WARNING: u64 = 2 * 3600; // the wallet should sign a new sign-in this long before expiry
pub const RETRY_SECONDS: u64 = 5;
pub const HOLD_SECONDS: u64 = 40; // past the 35 seconds that a pool's call on a share may take
pub const INFLIGHT_SECONDS: u64 = 30;
pub const SHARES_PER_SECOND: u32 = 8; // below the 10 a second that the pool checks (PS-2)
pub const QUEUE_MAX: usize = 64;
pub const AHEAD_SECONDS: u64 = 20; // work on a parent the node does not know is mined for this long
pub const BEHIND_SECONDS: u64 = 120; // a pool whose work is behind our tip for this long is reported
pub const LOW_SHARES_ALARM: u32 = 3; // the pool called this many valid shares low in a row

#[derive(Clone, Debug)]
pub struct Signin {
    pub addr: Addr,
    pub pk: Vec<u8>,
    pub expiry: u64,
    pub sig: Vec<u8>,
}

#[derive(Clone, Debug)]
pub enum Action {
    Hello(Signin),
    Work(String),
    Share(String, String, u64),
}

impl Action {
    fn kind(&self) -> &'static str {
        match self {
            Action::Hello(_) => "hello",
            Action::Work(_) => "work",
            Action::Share(..) => "share",
        }
    }
}

/// What a pool sent for work, as read from its answer; a field the answer lacked or had in the
/// wrong form is None (and the work is then refused by `check_work`).
#[derive(Clone, Debug, Default)]
pub struct WorkReply {
    pub job: Option<String>,
    pub header: Option<Vec<u8>>,
    pub target: Option<Hash>,
    pub share_target: Option<Hash>,
    pub height: Option<u64>,
}

#[derive(Clone, Debug)]
pub enum Reply {
    Refused(String),
    Hello { session: String, until: u64 },
    Work(WorkReply),
    Share { block: bool },
    Unsent, // the request was not all written: the pool cannot have it
}

#[derive(Clone, Debug)]
pub struct Alarm {
    pub kind: &'static str,
    pub text: String,
}

pub struct MemberStatus {
    pub mode: &'static str,
    pub signed_in: bool,
    pub working: bool,
    pub alarms: Vec<&'static str>,
    pub signin_expiring: bool,
    pub shares: u64,
    pub accepted: u64,
    pub blocks: u64,
}

enum Verdict {
    Ok,
    Stale,
    Far,
    Bad(&'static str),
}

pub struct PoolMember {
    params: Arc<Params>,
    pub miner: Arc<Miner>,
    ahead: Option<(Id, u64, bool)>, // (parent id, since, race): work on a parent the node does not know
    gave_up: Option<(Id, bool)>,    // (parent id, race): a parent not learned in time; its work is not mined
    pub fallback_alone: bool,
    pub signin: Option<Signin>,
    pub mode: &'static str, // "pool", or "alone" after an alarm when the operator set that
    pub session: Option<String>,
    until: u64,
    pub job: Option<String>,
    last_work: Option<u64>,
    tip_seen: Option<Id>,
    pub want_work: bool,
    retry_at: u64,
    inflight: HashMap<&'static str, u64>,
    /// `(job, nonce, is_block)` waiting to be handed in; winning blocks sit ahead of plain shares
    queue: Vec<(String, u64, bool)>,
    /// shares handed in a second time after a `busy` or no answer (never a third)
    resent: Vec<(String, u64)>,
    /// shares the pool did not answer, held until its call on them is surely over
    held: Vec<(u64, String, u64, bool)>,
    /// winning blocks currently in flight so a retry keeps block priority
    inflight_blocks: Vec<(String, u64)>,
    sent_sec: u64,
    sent_n: u32,
    behind_since: Option<u64>,
    low_run: u32,
    pub alarms: Vec<Alarm>,
    pub shares_sent: u64,
    pub shares_ok: u64,
    pub blocks: u64,
}

fn knows_parent(core: &Core, parent: &Id) -> Result<bool, Fault> {
    Ok(core.header(parent)?.is_some())
}

impl PoolMember {
    pub fn new(params: Arc<Params>, miner: Arc<Miner>, fallback_alone: bool) -> PoolMember {
        PoolMember {
            params,
            miner,
            ahead: None,
            gave_up: None,
            fallback_alone,
            signin: None,
            mode: "pool",
            session: None,
            until: 0,
            job: None,
            last_work: None,
            tip_seen: None,
            want_work: true,
            retry_at: 0,
            inflight: HashMap::new(),
            queue: Vec::new(),
            resent: Vec::new(),
            held: Vec::new(),
            inflight_blocks: Vec::new(),
            sent_sec: u64::MAX,
            sent_n: 0,
            behind_since: None,
            low_run: 0,
            alarms: Vec::new(),
            shares_sent: 0,
            shares_ok: 0,
            blocks: 0,
        }
    }

    // ------------------------------------------------------------------ the sign-in
    /// What the wallet signed (the fields of `/pool/hello`).
    pub fn set_signin(&mut self, s: Signin) {
        self.signin = Some(s);
        self.session = None;
        self.retry_at = 0;
        self.inflight.remove("hello");
        if self.mode == "alone" && self.alarms.is_empty() {
            self.mode = "pool";
        }
    }

    /// True when the wallet should sign a new sign-in: none is held, or it is within 2 hours of its expiry.
    pub fn signin_expiring(&self, now: u64) -> bool {
        self.signin
            .as_ref()
            .is_none_or(|s| s.expiry <= now.saturating_add(EXPIRY_WARNING))
    }

    // ------------------------------------------------------------------ alarms
    /// Report the pool and stop its work. A fault of the pool sends the node mining alone if the
    /// operator set that; a passing condition (`fallback` false) does not.
    fn alarm(&mut self, kind: &'static str, text: &str, fallback: bool) {
        self.miner.clear_job();
        self.job = None;
        if fallback && self.fallback_alone {
            self.mode = "alone";
        }
        if self.alarms.iter().any(|a| a.kind == kind) {
            return;
        }
        self.alarms.push(Alarm {
            kind,
            text: text.into(),
        });
        if self.alarms.len() > 16 {
            self.alarms.remove(0);
        }
        let line = format!("pool alarm {kind}: {text}");
        if fallback {
            log::error(&line)
        } else {
            log::warn(&line)
        }
    }

    /// Alarms that are listed only while their condition lasts: it is over.
    fn over(&mut self, kinds: &[&str]) {
        let gone: Vec<&str> = self
            .alarms
            .iter()
            .filter(|a| kinds.contains(&a.kind))
            .map(|a| a.kind)
            .collect();
        if !gone.is_empty() {
            self.alarms.retain(|a| !kinds.contains(&a.kind));
            log::info(&format!("pool alarm over: {}", gone.join(", ")));
        }
    }

    pub fn clear_alarms(&mut self) {
        self.alarms.clear();
        if self.mode == "alone" {
            self.mode = "pool";
            self.want_work = true;
        }
    }

    // ------------------------------------------------------------------ what to send
    pub fn actions(&mut self, core: &Core, now: u64, ready: bool) -> Result<Vec<Action>, Fault> {
        let mut out = Vec::new();
        if self.mode != "pool" || self.signin.is_none() {
            return Ok(out);
        }
        self.collect();
        if !ready {
            // the node is not in step: no work (P-3)
            if self.job.is_some() {
                self.miner.clear_job();
                self.job = None;
                self.want_work = true;
            }
            self.queue.clear();
            self.held.clear();
            self.inflight_blocks.clear();
            return Ok(out);
        }
        self.check_ahead(core, now)?;
        if self.mode != "pool" {
            return Ok(out);
        }
        let signin = self.signin.clone().unwrap();
        if signin.expiry <= now {
            return Ok(out);
        }
        if self.session.is_none() || now >= self.until {
            self.session = None;
            if now >= self.retry_at && self.free("hello", now) {
                out.push(Action::Hello(signin));
            }
            return Ok(out);
        }
        let session = self.session.clone().unwrap();
        if self.sent_sec != now {
            self.sent_sec = now;
            self.sent_n = 0;
        }
        while let Some(i) = self.held.iter().position(|h| h.0 <= now) {
            let (_, job, nonce, is_block) = self.held.remove(i);
            self.enqueue(job, nonce, is_block);
        }
        while !self.queue.is_empty() && self.sent_n < SHARES_PER_SECOND {
            let (job, nonce, is_block) = self.queue.remove(0);
            if Some(&job) != self.job.as_ref() {
                continue; // nothing is handed in for an old job (M10)
            }
            self.sent_n += 1;
            if !self.resent.iter().any(|k| k.0 == job && k.1 == nonce) {
                self.shares_sent += 1; // a share handed in again is counted once
            }
            if is_block {
                self.inflight_blocks.push((job.clone(), nonce));
                if self.inflight_blocks.len() > QUEUE_MAX {
                    self.inflight_blocks.remove(0);
                }
            }
            out.push(Action::Share(session.clone(), job, nonce));
        }
        if self.work_due(core, now) && self.free("work", now) {
            out.push(Action::Work(session));
        }
        Ok(out)
    }

    /// Work on a parent the node does not know is mined for at most AHEAD_SECONDS.
    fn check_ahead(&mut self, core: &Core, now: u64) -> Result<(), Fault> {
        let Some((parent, since, race)) = self.ahead else {
            return Ok(());
        };
        if self.job.is_none() {
            return Ok(());
        }
        if knows_parent(core, &parent)? {
            self.ahead = None;
        } else if now.saturating_sub(since) >= AHEAD_SECONDS {
            self.ahead = None;
            self.gave_up = Some((parent, race));
            // in a race the parent is a block of our tip's height that our node keeps no copy of
            // (07 §2: no more work than the tip): it waits for the next block, not a fault of the pool
            self.alarm(
                "pool_ahead",
                "the node has not learned the parent of the pool's work in 20 seconds",
                !race,
            );
        }
        Ok(())
    }

    fn free(&mut self, kind: &'static str, now: u64) -> bool {
        if let Some(&t) = self.inflight.get(kind) {
            if now.saturating_sub(t) < INFLIGHT_SECONDS {
                return false;
            }
        }
        self.inflight.insert(kind, now);
        true
    }

    fn work_due(&self, core: &Core, now: u64) -> bool {
        if now < self.retry_at {
            return false;
        }
        self.job.is_none()
            || self.want_work
            || Some(core.tip.id) != self.tip_seen
            || self.last_work.is_none_or(|t| now.saturating_sub(t) >= REFRESH_SECONDS)
    }

    fn enqueue(&mut self, job: String, nonce: u64, is_block: bool) {
        if Some(&job) != self.job.as_ref() {
            return;
        }
        if is_block {
            if self.queue.len() >= QUEUE_MAX {
                let Some(victim) = self.queue.iter().rposition(|q| !q.2) else {
                    return;
                };
                self.queue.remove(victim);
            }
            let pos = self.queue.iter().position(|q| !q.2).unwrap_or(self.queue.len());
            self.queue.insert(pos, (job, nonce, true));
        } else if self.queue.len() < QUEUE_MAX {
            self.queue.push((job, nonce, false));
        }
    }

    fn collect(&mut self) {
        for (job, nonce, _h, is_block) in self.miner.poll() {
            self.enqueue(job, nonce, is_block);
        }
    }

    // ------------------------------------------------------------------ what came back
    pub fn answer(&mut self, core: &Core, action: &Action, reply: Option<Reply>, now: u64) -> Result<(), Fault> {
        let kind = action.kind();
        let is_block = match action {
            Action::Share(_, job, nonce) => {
                if let Some(i) = self.inflight_blocks.iter().position(|k| k.0 == *job && k.1 == *nonce) {
                    self.inflight_blocks.remove(i);
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        self.inflight.remove(if kind == "share" { "_" } else { kind });
        let Some(reply) = reply else {
            self.retry_at = now + RETRY_SECONDS;
            // the pool's call may still hold the share (and give it back later): handed in again
            // only after that call is surely over, or it would be called a duplicate and lost
            self.again(action, Some(now + HOLD_SECONDS), is_block);
            return Ok(());
        };
        if let Reply::Unsent = reply {
            self.retry_at = now + RETRY_SECONDS;
            self.again(action, None, is_block); // the pool never had it: handed in again at once
            return Ok(());
        }
        match (kind, reply) {
            ("hello", Reply::Hello { until, .. }) if until <= now => {
                self.retry_at = now + RETRY_SECONDS; // a session that has run out already
            }
            ("hello", Reply::Hello { session, until }) => {
                self.session = Some(session);
                self.until = until;
                self.want_work = true;
            }
            ("hello", Reply::Refused(err)) => {
                self.retry_at = now
                    + if err == "too_many" || err == "busy" {
                        60
                    } else {
                        RETRY_SECONDS * 6
                    };
                if err == "not_allowed" || err == "bad_request" {
                    self.alarm("signin", &format!("the pool does not take our sign-in: {err}"), true);
                }
            }
            ("work", Reply::Work(w)) => self.take_work(core, w, now)?,
            ("work", Reply::Refused(err)) => {
                if err == "no_session" {
                    self.session = None;
                } else {
                    self.retry_at = now + RETRY_SECONDS;
                }
            }
            ("share", Reply::Share { block }) => {
                self.low_run = 0;
                self.shares_ok += 1;
                if block {
                    self.blocks += 1;
                }
            }
            ("share", Reply::Refused(err)) => match err.as_str() {
                "old_job" => self.want_work = true,
                "no_session" => self.session = None,
                "low_share" => {
                    self.low_run += 1; // the miner checked it against the share target it was given
                    if self.low_run >= LOW_SHARES_ALARM {
                        self.alarm(
                            "pool_low_share",
                            "the pool calls shares low that meet the share target it sent",
                            true,
                        );
                    }
                }
                "too_many" => self.retry_at = self.retry_at.max(now + 1),
                "busy" => self.again(action, None, is_block),
                _ => {}
            },
            _ => self.retry_at = now + RETRY_SECONDS,
        }
        Ok(())
    }

    /// A share the pool answered `busy`, never got, or did not answer (then `hold` until), is handed
    /// in once more: the pool gives back the nonce of a share it did not judge (and answers
    /// `duplicate` for one it did).
    fn again(&mut self, action: &Action, hold: Option<u64>, is_block: bool) {
        let Action::Share(_, job, nonce) = action else {
            return;
        };
        let key = (job.clone(), *nonce);
        if self.resent.contains(&key) {
            self.resent.retain(|k| *k != key);
            return;
        }
        if Some(job) != self.job.as_ref() {
            return;
        }
        if self.queue.len() + self.held.len() >= QUEUE_MAX {
            if !is_block {
                return;
            }
            if let Some(v) = self.queue.iter().rposition(|q| !q.2) {
                self.queue.remove(v);
            } else if let Some(v) = self.held.iter().rposition(|h| !h.3) {
                self.held.remove(v);
            } else {
                return;
            }
        }
        match hold {
            Some(at) => self.held.push((at, key.0.clone(), key.1, is_block)),
            None => self.enqueue(key.0.clone(), key.1, is_block),
        }
        self.resent.push(key);
        if self.resent.len() > QUEUE_MAX {
            self.resent.remove(0);
        }
    }

    fn take_work(&mut self, core: &Core, r: WorkReply, now: u64) -> Result<(), Fault> {
        match self.check_work(core, &r)? {
            Verdict::Far => {
                // our node is behind the pool (after a restart, while it catches up): no work until
                // it has caught up; listed while it lasts, and not a fault of the pool
                self.alarm("pool_work", "the work is more than one block ahead of our tip", false);
                self.retry_at = now + RETRY_SECONDS;
                return Ok(());
            }
            Verdict::Stale => {
                self.tip_seen = None;
                match self.behind_since {
                    None => self.behind_since = Some(now),
                    Some(t) if now.saturating_sub(t) >= BEHIND_SECONDS => self.alarm(
                        "pool_behind",
                        "the pool's work has been behind our chain for a long time",
                        true,
                    ),
                    _ => {}
                }
                self.retry_at = now + RETRY_SECONDS;
                return Ok(());
            }
            Verdict::Bad(why) => {
                self.alarm("pool_work", why, true);
                self.retry_at = now + RETRY_SECONDS; // not ten times a second (review of 2026-12-02)
                return Ok(());
            }
            Verdict::Ok => {}
        }
        self.behind_since = None;
        self.over(&["pool_work", "pool_behind"]);
        let h = r.header.unwrap();
        let mut prev = [0u8; 32];
        prev.copy_from_slice(&h[10..42]);
        if knows_parent(core, &prev)? {
            self.ahead = None;
            self.gave_up = None;
            self.over(&["pool_ahead"]);
        } else if let Some((p, race)) = self.gave_up.filter(|g| g.0 == prev) {
            // the same parent that the node did not learn in time: no work on it until the pool's
            // work changes or the node learns it (the next work is looked at again)
            self.alarm(
                "pool_ahead",
                "the node has not learned the parent of the pool's work in 20 seconds",
                !race,
            );
            self.gave_up = Some((p, race));
            self.retry_at = now + RETRY_SECONDS;
            return Ok(());
        } else if self.ahead.is_none_or(|a| a.0 != prev) {
            let height = u64::from_le_bytes(h[2..10].try_into().unwrap());
            let race = height == core.tip.height + 1;
            self.ahead = Some((prev, now, race));
            self.gave_up = None; // other work: a new look at it
        }
        let job = r.job.unwrap();
        self.job = Some(job.clone());
        self.last_work = Some(now);
        self.want_work = false;
        self.tip_seen = Some(core.tip.id);
        self.queue.retain(|q| q.0 == job);
        self.held.retain(|q| q.1 == job);
        self.inflight_blocks.retain(|k| k.0 == job);
        self.miner.set_job(job, &h, r.target.unwrap(), r.share_target);
        Ok(())
    }

    /// Ok when the work may be mined; Stale when the pool is a block or more behind our tip; Far
    /// when it is more than one block ahead of our tip (our node is behind); else what is wrong
    /// with it. Work on a block at our tip's height other than our tip (two blocks found at once,
    /// the pool saw the other first) is taken: a race, not a fault.
    fn check_work(&self, core: &Core, r: &WorkReply) -> Result<Verdict, Fault> {
        let p = &self.params;
        let Some(h) = r.header.as_ref().filter(|h| h.len() == 194) else {
            return Ok(Verdict::Bad("the header is not 194 bytes"));
        };
        let (Some(t), Some(s), Some(_)) = (r.target, r.share_target, r.job.as_ref().filter(|j| !j.is_empty())) else {
            return Ok(Verdict::Bad("target, share target or job have the wrong form"));
        };
        let height = u64::from_le_bytes(h[2..10].try_into().unwrap());
        let mut prev = [0u8; 32];
        prev.copy_from_slice(&h[10..42]);
        if r.height != Some(height) {
            return Ok(Verdict::Bad("the height does not match the header"));
        }
        if h[50..82] != t[..] {
            return Ok(Verdict::Bad("the target does not match the header"));
        }
        let limit = U512::from_be32(&p.pow_limit);
        let (target, share) = (U512::from_be32(&t), U512::from_be32(&s));
        if target.is_zero() || target > limit {
            return Ok(Verdict::Bad("the target is outside 1 to POW_LIMIT"));
        }
        let rule = target.mul_u64(64).min(limit);
        if share < rule || share < target || share > limit {
            return Ok(Verdict::Bad(
                "the share target is harder than the rule of the pool allows",
            ));
        }
        let tip_h = core.tip.height;
        if height <= tip_h {
            return Ok(Verdict::Stale);
        }
        if height > tip_h + 2 {
            return Ok(Verdict::Far);
        }
        // on our tip or another block of its height (a race), or one block ahead of us
        if let Some(ph) = core.header(&prev)? {
            // the parent is known: the target is what we compute
            if u64::from_le_bytes(ph[2..10].try_into().unwrap()) + 1 != height {
                return Ok(Verdict::Bad("the height does not follow its parent"));
            }
            if let Some(want) = core.next_target(&prev)? {
                if want != t {
                    return Ok(Verdict::Bad("the target is not the one our header chain demands"));
                }
            }
        }
        Ok(Verdict::Ok)
    }

    pub fn status(&self, now: u64) -> MemberStatus {
        MemberStatus {
            mode: self.mode,
            signed_in: self.session.is_some(),
            working: self.job.is_some(),
            alarms: self.alarms.iter().map(|a| a.kind).collect(),
            signin_expiring: self.signin_expiring(now),
            shares: self.shares_sent,
            accepted: self.shares_ok,
            blocks: self.blocks,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::Limits;
    use crate::testnet::test_values;

    fn test_member(name: &str) -> (PoolMember, Core, std::path::PathBuf, u64) {
        let d = std::env::temp_dir().join(format!("goose-member-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let now = 1_800_000_030u64;
        let p = Arc::new(
            Params::new(test_values("goosecoin-3-test", &[], Some((now - 30) as i128)).unwrap()).unwrap(),
        );
        let core = Core::open(p.clone(), &d, None, &[], U512::ZERO, Limits::default()).unwrap();
        let mut m = PoolMember::new(p.clone(), Arc::new(Miner::new(p)), false);
        let signin = Signin {
            addr: [1; 32],
            pk: vec![2; 32],
            expiry: now + 7200,
            sig: vec![3; 64],
        };
        m.set_signin(signin.clone());
        m.answer(
            &core,
            &Action::Hello(signin),
            Some(Reply::Hello {
                session: "s".into(),
                until: now + 3600,
            }),
            now,
        )
        .unwrap();
        m.job = Some("j".into());
        m.want_work = false;
        m.last_work = Some(now);
        m.tip_seen = Some(core.tip.id);
        (m, core, d, now)
    }

    fn share_nonces(actions: Vec<Action>) -> Vec<u64> {
        actions
            .into_iter()
            .filter_map(|a| match a {
                Action::Share(_, _, n) => Some(n),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn winning_block_evicts_plain_share_and_jumps_ahead_of_full_queue() {
        let (mut m, core, d, now) = test_member("block-prio");
        for n in 1..=(QUEUE_MAX as u64) {
            m.enqueue("j".into(), n, false);
        }
        assert_eq!(m.queue.len(), QUEUE_MAX);
        // Stale-job block must not evict live shares.
        m.enqueue("old".into(), 777, true);
        assert_eq!(m.queue.len(), QUEUE_MAX);
        assert_eq!(m.queue[0].1, 1);

        // Winning blocks for the active job evict newest plain shares and jump ahead in FIFO order.
        m.enqueue("j".into(), 999, true);
        m.enqueue("j".into(), 1000, true);
        assert_eq!(m.queue.len(), QUEUE_MAX);
        let sent = share_nonces(m.actions(&core, now, true).unwrap());
        assert_eq!(&sent[..3], &[999, 1000, 1]);
        drop(core);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn winning_block_retry_survives_full_share_queue_on_busy_and_timeout() {
        let (mut m, core, d, now) = test_member("block-retry");
        // Busy retry while queue is full of plain shares.
        m.enqueue("j".into(), 500, true);
        assert_eq!(share_nonces(m.actions(&core, now, true).unwrap()), vec![500]);
        for n in 1..=(QUEUE_MAX as u64) {
            m.enqueue("j".into(), n, false);
        }
        m.answer(
            &core,
            &Action::Share("s".into(), "j".into(), 500),
            Some(Reply::Refused("busy".into())),
            now,
        )
        .unwrap();
        assert_eq!(m.queue.len(), QUEUE_MAX);
        let sent = share_nonces(m.actions(&core, now + 1, true).unwrap());
        assert_eq!(sent[0], 500, "retried winning block must not be dropped or stuck behind plain shares");

        // Timeout (held) retry while queue is full of plain shares.
        m.enqueue("j".into(), 600, true);
        let sent2 = share_nonces(m.actions(&core, now + 2, true).unwrap());
        assert_eq!(sent2[0], 600);
        m.queue.clear();
        for n in 100..(100 + QUEUE_MAX as u64) {
            m.enqueue("j".into(), n, false);
        }
        m.answer(&core, &Action::Share("s".into(), "j".into(), 600), None, now + 2)
            .unwrap();
        assert_eq!(m.queue.len() + m.held.len(), QUEUE_MAX);
        // Refill queue to QUEUE_MAX before the hold expires.
        m.enqueue("j".into(), 9999, false);
        assert_eq!(m.queue.len(), QUEUE_MAX);
        let sent3 = share_nonces(m.actions(&core, now + 2 + HOLD_SECONDS, true).unwrap());
        assert_eq!(sent3[0], 600, "held winning block must re-enter ahead of a full share queue");
        drop(core);
        let _ = std::fs::remove_dir_all(&d);
    }
}
