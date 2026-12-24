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
/// The longest wait before the pool is asked again: after a sign-in it had no time for.
pub const RETRY_MAX_SECONDS: u64 = 60;
/// A silence counts only while calls keep failing: a gap this long without a failed call (the node out of step,
/// a computer asleep) starts the count again.
pub const QUIET_GAP: u64 = 60;
pub const HOLD_SECONDS: u64 = 40; // past the 35 seconds that a pool's call on a share may take
pub const INFLIGHT_SECONDS: u64 = 30;
pub const SHARES_PER_SECOND: u32 = 8; // below the 10 a second that the pool checks (PS-2)
pub const QUEUE_MAX: usize = 64;
/// A share that wins a block is handed in up to this many times after `busy`, no answer or `too_many`
/// (a plain share up to twice): the pool answers `duplicate` for one it already judged.
pub const BLOCK_TRIES: u8 = 3;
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
    /// seconds the pool has not answered at all (0 while it answers)
    pub quiet: u64,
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
    queue: Vec<(String, u64)>,
    /// shares handed in a second time after a `busy` or no answer (never a third)
    resent: Vec<(String, u64)>,
    /// shares the pool did not answer, held until its call on them is surely over
    held: Vec<(u64, String, u64)>,
    /// shares of the current job that meet the block target, and how often each was handed in
    /// again: they go ahead of plain shares and are never dropped for a full queue while a plain
    /// share holds a place (idea by SidGrip, community PR 74)
    wins: Vec<(String, u64, u8)>,
    sent_sec: u64,
    sent_n: u32,
    behind_since: Option<u64>,
    /// since when the pool has not answered at all (no reply, or a request it never got); any answer,
    /// a refusal too, ends it. The wallet moves to its built-in backup pool after a long silence.
    quiet_since: Option<u64>,
    last_unanswered: u64,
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
            wins: Vec::new(),
            sent_sec: u64::MAX,
            sent_n: 0,
            behind_since: None,
            quiet_since: None,
            last_unanswered: 0,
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
        // the computer's clock was set back: the waits do not grow by it, and a silence counts on from now
        self.retry_at = self.retry_at.min(now + RETRY_MAX_SECONDS);
        self.last_work = self.last_work.map(|t| t.min(now));
        self.quiet_since = self.quiet_since.map(|t| t.min(now));
        self.last_unanswered = self.last_unanswered.min(now);
        self.collect();
        if !ready {
            // the node is not in step: no work (P-3)
            self.drop_job();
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
            let (_, job, nonce) = self.held.remove(i);
            if !self.enqueue(job.clone(), nonce) {
                self.settled(&Action::Share(String::new(), job, nonce));
            }
        }
        while !self.queue.is_empty() && self.sent_n < SHARES_PER_SECOND {
            let (job, nonce) = self.queue.remove(0);
            if Some(&job) != self.job.as_ref() && !self.is_win(&job, nonce) {
                continue; // no plain share is handed in for an old job (M10)
            }
            self.sent_n += 1;
            if !self.resent.iter().any(|k| k.0 == job && k.1 == nonce) {
                self.shares_sent += 1; // a share handed in again is counted once
            }
            out.push(Action::Share(session.clone(), job, nonce));
        }
        if self.work_due(core, now) && self.free("work", now) {
            out.push(Action::Work(session));
        }
        Ok(out)
    }

    /// Stops mining the job and lets go of its shares; new work is asked for.
    fn drop_job(&mut self) {
        if self.job.is_some() {
            self.miner.clear_job();
            self.job = None;
            self.want_work = true;
        }
        self.queue.clear();
        self.held.clear();
        self.wins.clear();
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

    fn collect(&mut self) {
        for (job, nonce, _h, block) in self.miner.poll() {
            self.found(job, nonce, block);
        }
    }

    /// A share the miner found; `block`: it also meets the block target.
    fn found(&mut self, job: String, nonce: u64, block: bool) {
        // bounded like the queue; a block past that waits as a plain share (one job never finds so many)
        if block && Some(&job) == self.job.as_ref() && !self.is_win(&job, nonce) && self.wins.len() < QUEUE_MAX {
            self.wins.push((job.clone(), nonce, 0));
        }
        if !self.enqueue(job.clone(), nonce) {
            self.settled(&Action::Share(String::new(), job, nonce)); // no place: not waiting either
        }
    }

    /// The pool has given its last word on a share: it is no longer a block waiting to be handed in.
    fn settled(&mut self, action: &Action) {
        if let Action::Share(_, job, nonce) = action {
            self.wins.retain(|w| !(w.0 == *job && w.1 == *nonce));
        }
    }

    fn is_win(&self, job: &str, nonce: u64) -> bool {
        self.wins.iter().any(|w| w.0 == job && w.1 == nonce)
    }

    /// Puts a share in the queue: a winning block ahead of every plain share (after the winning
    /// blocks already waiting), a plain share at the end. In a full queue a plain share is dropped
    /// and a winning block takes the place of the newest plain share. False when it found no place.
    fn enqueue(&mut self, job: String, nonce: u64) -> bool {
        let win = self.is_win(&job, nonce);
        if self.queue.len() >= QUEUE_MAX && !(win && self.drop_a_share(false)) {
            return false;
        }
        let at = if win {
            self.queue
                .iter()
                .position(|q| !self.is_win(&q.0, q.1))
                .unwrap_or(self.queue.len())
        } else {
            self.queue.len()
        };
        self.queue.insert(at, (job, nonce));
        true
    }

    /// Makes a place for a winning block: drops the newest plain share in the queue, else (with
    /// `held_too`) the newest plain share held. False when every place holds a winning block.
    fn drop_a_share(&mut self, held_too: bool) -> bool {
        if let Some(i) = self.queue.iter().rposition(|q| !self.is_win(&q.0, q.1)) {
            self.queue.remove(i);
            return true;
        }
        if held_too {
            if let Some(i) = self.held.iter().rposition(|h| !self.is_win(&h.1, h.2)) {
                self.held.remove(i);
                return true;
            }
        }
        false
    }

    // ------------------------------------------------------------------ what came back
    pub fn answer(&mut self, core: &Core, action: &Action, reply: Option<Reply>, now: u64) -> Result<(), Fault> {
        let kind = action.kind();
        self.inflight.remove(if kind == "share" { "_" } else { kind });
        if matches!(reply, None | Some(Reply::Unsent)) {
            if self.quiet_since.is_none() || now.saturating_sub(self.last_unanswered) > QUIET_GAP {
                self.quiet_since = Some(now);
            }
            self.last_unanswered = now;
        } else {
            self.quiet_since = None;
        }
        let Some(reply) = reply else {
            self.retry_at = now + RETRY_SECONDS;
            // the pool's call may still hold the share (and give it back later): handed in again
            // only after that call is surely over, or it would be called a duplicate and lost
            self.again(action, Some(now + HOLD_SECONDS));
            return Ok(());
        };
        if let Reply::Unsent = reply {
            self.retry_at = now + RETRY_SECONDS;
            self.again(action, None); // the pool never had it: handed in again at once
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
                        RETRY_MAX_SECONDS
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
                    if err == "not_ready" && self.want_work {
                        // the held job is dead (old, or of an ended session) and the pool has no other yet
                        self.drop_job();
                    }
                }
            }
            ("share", Reply::Share { block }) => {
                self.settled(action);
                self.low_run = 0;
                self.shares_ok += 1;
                if block {
                    self.blocks += 1;
                }
            }
            ("share", Reply::Refused(err)) => match err.as_str() {
                "old_job" => {
                    self.settled(action);
                    self.want_work = true;
                }
                "no_session" => {
                    self.settled(action);
                    self.session = None;
                }
                "low_share" => {
                    self.settled(action);
                    self.low_run += 1; // the miner checked it against the share target it was given
                    if self.low_run >= LOW_SHARES_ALARM {
                        self.alarm(
                            "pool_low_share",
                            "the pool calls shares low that meet the share target it sent",
                            true,
                        );
                    }
                }
                "too_many" => {
                    self.retry_at = self.retry_at.max(now + 1);
                    // refused before it was judged (PS-2): a plain share is let go, a block is
                    // handed in again from the next second on (the pool counts a second at a time)
                    if let Action::Share(_, job, nonce) = action {
                        if self.is_win(job, *nonce) {
                            self.again(action, Some(now + 1));
                        }
                    }
                }
                "busy" => self.again(action, None),
                _ => self.settled(action),
            },
            _ => {
                self.settled(action);
                self.retry_at = now + RETRY_SECONDS;
            }
        }
        Ok(())
    }

    /// A share the pool answered `busy`, never got, or did not answer (then `hold` until), is handed
    /// in once more (a winning block up to BLOCK_TRIES times in all, also after `too_many`): the
    /// pool gives back the nonce of a share it did not judge (and answers `duplicate` for one it did).
    fn again(&mut self, action: &Action, hold: Option<u64>) {
        let Action::Share(_, job, nonce) = action else {
            return;
        };
        let key = (job.clone(), *nonce);
        if let Some(w) = self.wins.iter_mut().find(|w| w.0 == key.0 && w.1 == key.1) {
            // a winning block: handed in up to BLOCK_TRIES times, and a plain share makes way for it
            if w.2 + 1 >= BLOCK_TRIES {
                self.resent.retain(|k| *k != key);
                self.settled(action);
                return;
            }
            w.2 += 1;
            let room = self.queue.len() + self.held.len() < QUEUE_MAX || self.drop_a_share(true);
            let placed = room
                && match hold {
                    Some(at) => {
                        self.held.push((at, key.0.clone(), key.1));
                        true
                    }
                    None => self.enqueue(key.0.clone(), key.1),
                };
            if !placed {
                self.resent.retain(|k| *k != key);
                self.settled(action);
                return;
            }
            if !self.resent.contains(&key) {
                self.resent.push(key);
                if self.resent.len() > QUEUE_MAX {
                    self.resent.remove(0);
                }
            }
            return;
        }
        if self.resent.contains(&key) {
            self.resent.retain(|k| *k != key);
            return;
        }
        if self.queue.len() + self.held.len() < QUEUE_MAX && Some(job) == self.job.as_ref() {
            match hold {
                Some(at) => self.held.push((at, key.0.clone(), key.1)),
                None => self.queue.push(key.clone()),
            }
            self.resent.push(key);
            if self.resent.len() > QUEUE_MAX {
                self.resent.remove(0);
            }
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
        // a winning block outlives its job: the pool still takes it on the last templates of its tip
        let keep = |j: &str, n: u64| j == job || self.wins.iter().any(|w| w.0 == j && w.1 == n);
        self.queue.retain(|q| keep(&q.0, q.1));
        self.held.retain(|h| keep(&h.1, h.2));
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
            quiet: match self.quiet_since {
                Some(t) if now.saturating_sub(self.last_unanswered) <= QUIET_GAP => now.saturating_sub(t),
                _ => 0,
            },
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

    const NOW: u64 = 1_800_000_030;

    /// A member signed in to a pool with job "j", and its node (the folder is removed on drop).
    struct Fixture {
        m: PoolMember,
        core: Core,
        dir: std::path::PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn member(name: &str) -> Fixture {
        let dir = std::env::temp_dir().join(format!("goose-member-unit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = Arc::new(Params::new(test_values("goosecoin-3-test", &[], Some((NOW - 30) as i128)).unwrap()).unwrap());
        let core = Core::open(p.clone(), &dir, None, &[], U512::ZERO, Limits::default()).unwrap();
        let mut m = PoolMember::new(p.clone(), Arc::new(Miner::new(p)), false);
        let signin = Signin {
            addr: [1; 32],
            pk: vec![2; 32],
            expiry: NOW + 7200,
            sig: vec![3; 64],
        };
        m.set_signin(signin.clone());
        let hello = Some(Reply::Hello {
            session: "s".into(),
            until: NOW + 3600,
        });
        m.answer(&core, &Action::Hello(signin), hello, NOW).unwrap();
        m.job = Some("j".into());
        Fixture { m, core, dir }
    }

    impl Fixture {
        /// The shares handed in now, in order.
        fn sent(&mut self, now: u64) -> Vec<u64> {
            let acts = self.m.actions(&self.core, now, true).unwrap();
            acts.into_iter()
                .filter_map(|a| match a {
                    Action::Share(_, _, n) => Some(n),
                    _ => None,
                })
                .collect()
        }

        fn answer(&mut self, nonce: u64, reply: Option<Reply>, now: u64) {
            let share = Action::Share("s".into(), "j".into(), nonce);
            self.m.answer(&self.core, &share, reply, now).unwrap();
        }

        fn fill(&mut self, from: u64) {
            for n in from..from + QUEUE_MAX as u64 {
                self.m.found("j".into(), n, false);
            }
        }

        fn waiting(&self) -> Vec<u64> {
            self.m.queue.iter().map(|q| q.1).collect()
        }
    }

    fn refused(err: &str) -> Option<Reply> {
        Some(Reply::Refused(err.into()))
    }

    #[test]
    fn a_winning_block_takes_the_place_of_the_newest_share_in_a_full_queue() {
        let mut f = member("full");
        f.fill(1);
        f.m.found("j".into(), 65, false); // a plain share finds no place: dropped, as before
        f.m.found("old".into(), 700, true); // a block of an old job takes no place
        assert_eq!(f.waiting(), (1..=64).collect::<Vec<_>>());
        f.m.found("j".into(), 900, true);
        f.m.found("j".into(), 901, true);
        let w = f.waiting();
        assert_eq!(w.len(), QUEUE_MAX, "the queue stays bounded");
        assert_eq!(&w[..3], &[900, 901, 1], "blocks first, in the order found");
        assert!(
            !w.contains(&64) && !w.contains(&63),
            "the two newest plain shares made way"
        );
        assert_eq!(&f.sent(NOW)[..3], &[900, 901, 1]);
    }

    #[test]
    fn quiet_counts_only_silence_and_any_answer_ends_it() {
        let mut f = member("quiet");
        f.m.found("j".into(), 1, false);
        f.m.found("j".into(), 2, false);
        f.m.found("j".into(), 3, false);
        assert_eq!(f.m.status(NOW).quiet, 0, "the pool answered the hello");
        f.answer(1, None, NOW + 10);
        f.answer(2, Some(Reply::Unsent), NOW + 20);
        assert_eq!(f.m.status(NOW + 70).quiet, 60, "silent since the first unanswered call");
        f.answer(3, refused("busy"), NOW + 71);
        assert_eq!(f.m.status(NOW + 80).quiet, 0, "a refusal is an answer: the pool is there");
    }

    #[test]
    fn quiet_needs_calls_that_keep_failing() {
        let mut f = member("gap");
        f.m.found("j".into(), 1, false);
        f.m.found("j".into(), 2, false);
        f.answer(1, None, NOW + 10);
        assert_eq!(f.m.status(NOW + 10 + QUIET_GAP).quiet, QUIET_GAP);
        assert_eq!(f.m.status(NOW + 11 + QUIET_GAP).quiet, 0, "no call since: not a silence (asleep, out of step)");
        f.answer(2, None, NOW + 500);
        assert_eq!(f.m.status(NOW + 505).quiet, 5, "a new failure after the gap starts the count again");
    }

    #[test]
    fn a_silence_counts_on_after_the_clock_was_set_back() {
        let mut f = member("quiet-clock-back");
        f.m.found("j".into(), 1, false);
        f.answer(1, None, NOW);
        let back = NOW - 3600;
        f.m.actions(&f.core, back, true).unwrap();
        assert_eq!(f.m.status(back + QUIET_GAP).quiet, QUIET_GAP, "not an hour of a pool that looks well");
        assert_eq!(f.m.status(back + QUIET_GAP + 1).quiet, 0, "no call since: not a silence");
    }

    #[test]
    fn a_clock_set_back_does_not_make_the_wait_longer() {
        let mut f = member("clock-back");
        f.m.answer(&f.core, &Action::Work("s".into()), refused("busy"), NOW).unwrap();
        let back = NOW - 3600;
        assert!(f.m.actions(&f.core, back, true).unwrap().is_empty());
        assert!(f.m.actions(&f.core, back + RETRY_MAX_SECONDS - 1, true).unwrap().is_empty());
        let acts = f.m.actions(&f.core, back + RETRY_MAX_SECONDS, true).unwrap();
        assert!(matches!(acts[..], [Action::Work(_)]), "an hour's step back is not an hour's wait: {acts:?}");
    }

    #[test]
    fn new_work_comes_as_often_after_the_clock_was_set_back() {
        let mut f = member("work-clock-back");
        (f.m.want_work, f.m.last_work, f.m.tip_seen) = (false, Some(NOW), Some(f.core.tip.id));
        let back = NOW - 3600;
        assert!(f.m.actions(&f.core, back, true).unwrap().is_empty());
        let acts = f.m.actions(&f.core, back + REFRESH_SECONDS, true).unwrap();
        assert!(matches!(acts[..], [Action::Work(_)]), "not an hour on the old work: {acts:?}");
    }

    #[test]
    fn a_queue_of_only_winning_blocks_stays_bounded() {
        let mut f = member("blocks");
        for n in 0..QUEUE_MAX as u64 + 5 {
            f.m.found("j".into(), 1000 + n, true);
        }
        assert_eq!(f.m.queue.len(), QUEUE_MAX);
        assert!(f.m.wins.len() <= QUEUE_MAX);
        assert_eq!(f.m.queue[0].1, 1000, "the first blocks found keep their places");
    }

    #[test]
    fn a_winning_block_is_handed_in_three_times_even_when_shares_fill_the_queue() {
        let mut f = member("retry");
        f.m.found("j".into(), 500, true);
        assert_eq!(f.sent(NOW), vec![500]);
        f.fill(1);

        // 1: `busy` puts it back at once, ahead of a full queue of plain shares
        f.answer(500, refused("busy"), NOW);
        assert_eq!(f.m.queue.len(), QUEUE_MAX);
        assert_eq!(f.sent(NOW + 1)[0], 500);

        // 2: no answer holds it past the pool's call; a plain share makes way, and it comes back
        // first though the queue filled up again meanwhile
        f.m.queue.clear();
        f.fill(100);
        f.answer(500, None, NOW + 1);
        assert_eq!((f.m.queue.len(), f.m.held.len()), (QUEUE_MAX - 1, 1));
        assert!(!f.waiting().contains(&163), "the newest plain share made way");
        f.m.found("j".into(), 9_999, false);
        assert_eq!(f.m.queue.len(), QUEUE_MAX);
        let t = NOW + 1 + HOLD_SECONDS;
        assert_eq!(f.sent(t)[0], 500);

        // 3: the third time it is let go, like a plain share the second time
        f.answer(500, Some(Reply::Unsent), t);
        assert!(!f.waiting().contains(&500) && f.m.held.is_empty());
        assert!(f.m.wins.is_empty());
        // 8 a second: the block once, plus the 7 plain shares sent beside it the second and third time
        assert_eq!(f.m.shares_sent, 1 + 7 + 7, "a block handed in again is counted once");
    }

    #[test]
    fn too_many_puts_a_winning_block_back_and_lets_a_plain_share_go() {
        let mut f = member("too-many");
        f.m.found("j".into(), 7, false);
        f.m.found("j".into(), 8, true);
        assert_eq!(f.sent(NOW), vec![8, 7]);
        f.answer(7, refused("too_many"), NOW);
        f.answer(8, refused("too_many"), NOW);
        assert!(f.sent(NOW).is_empty(), "not again in the second the pool called full");
        assert_eq!(f.sent(NOW + 1), vec![8]);
    }

    #[test]
    fn a_pool_that_never_takes_a_block_gets_it_three_times_at_most() {
        for (name, reply) in [
            ("busy", refused("busy")),
            ("too_many", refused("too_many")),
            ("silent", None),
        ] {
            let mut f = member(name);
            f.m.found("j".into(), 8, true);
            let (mut t, mut handed) = (NOW, 0);
            while t < NOW + 10 * HOLD_SECONDS {
                for n in f.sent(t) {
                    assert_eq!(n, 8);
                    handed += 1;
                    f.answer(n, reply.clone(), t);
                }
                t += 1;
            }
            assert_eq!(handed, BLOCK_TRIES as usize, "{name}");
            assert!(f.m.wins.is_empty() && f.m.queue.is_empty() && f.m.held.is_empty() && f.m.resent.is_empty());
            assert_eq!(f.m.shares_sent, 1, "{name}: counted once");
        }
    }

    #[test]
    fn a_block_the_pool_has_judged_is_no_longer_waiting() {
        let mut f = member("settled");
        f.m.found("j".into(), 8, true);
        f.m.found("j".into(), 9, true);
        assert_eq!(f.sent(NOW), vec![8, 9]);
        f.answer(8, Some(Reply::Share { block: true }), NOW);
        f.answer(9, refused("duplicate"), NOW);
        assert!(f.m.wins.is_empty());
        assert_eq!(f.m.blocks, 1);
    }

    #[test]
    fn a_winning_block_is_still_handed_in_after_new_work_on_the_same_tip() {
        let mut f = member("next-job");
        f.m.found("j".into(), 7, false);
        f.m.found("j".into(), 8, true);
        assert_eq!(f.sent(NOW), vec![8, 7]);
        f.answer(8, None, NOW); // held past the pool's call
        f.m.found("j".into(), 9, false);
        f.m.found("j".into(), 10, true);
        let mut header = f.core.template([1; 32], &[], NOW, 0).unwrap().header.unwrap();
        header.resize(194, 0);
        let target: Hash = header[50..82].try_into().unwrap();
        let work = WorkReply {
            job: Some("k".into()),
            height: Some(f.core.tip.height + 1),
            header: Some(header),
            target: Some(target),
            share_target: Some(f.core.params.pow_limit),
        };
        f.m.answer(&f.core, &Action::Work("s".into()), Some(Reply::Work(work)), NOW).unwrap();
        assert_eq!(f.m.job.as_deref(), Some("k"));
        assert_eq!(f.sent(NOW + 1), vec![10], "the plain share went with its job");
        f.answer(10, refused("busy"), NOW + 1);
        assert_eq!(f.sent(NOW + 2), vec![10]);
        f.answer(10, refused("old_job"), NOW + 2); // the pool's last word
        assert_eq!(f.sent(NOW + HOLD_SECONDS), vec![8]);
    }

    #[test]
    fn a_node_out_of_step_forgets_its_waiting_blocks() {
        let mut f = member("new-job");
        f.m.found("j".into(), 8, true);
        assert_eq!(f.m.wins.len(), 1);
        let ready = f.m.actions(&f.core, NOW, false).unwrap(); // the node fell out of step
        assert!(ready.is_empty());
        assert!(f.m.wins.is_empty() && f.m.queue.is_empty());
    }

    #[test]
    fn a_dead_job_is_not_mined_while_the_pool_has_no_work() {
        let mut f = member("dead-job");
        let work = Action::Work("s".into());
        f.m.want_work = false; // the pool gave "j" a moment ago
        f.m.found("j".into(), 1, false);
        f.m.answer(&f.core, &work, refused("not_ready"), NOW).unwrap();
        assert!(f.m.status(NOW).working, "shares for earlier work still count");
        assert_eq!(f.sent(NOW), vec![1]);

        f.answer(1, refused("old_job"), NOW);
        f.m.found("j".into(), 2, true);
        f.m.answer(&f.core, &work, refused("busy"), NOW).unwrap();
        assert!(f.m.status(NOW).working, "busy says nothing about the pool's chain");
        // a thread hashes the job, and every hash is a find
        f.m.miner.set_job("j".into(), &[0; 194], [0xff; 32], None);
        f.m.miner.set_threads(1);
        let finds = |f: &Fixture, wait: u64| {
            f.m.miner.poll();
            std::thread::sleep(std::time::Duration::from_millis(wait));
            f.m.miner.poll().len()
        };
        assert!((0..100).any(|_| finds(&f, 50) > 0), "the thread is at work");
        f.m.answer(&f.core, &work, refused("not_ready"), NOW).unwrap();
        assert!(!f.m.status(NOW).working);
        finds(&f, 50); // what the thread had in hand
        assert_eq!(finds(&f, 200), 0, "the threads stop too");
        assert!(f.m.queue.is_empty() && f.m.wins.is_empty());
        assert!(f.m.alarms.is_empty() && f.m.mode == "pool", "waiting is not a fault of the pool");
        let acts = f.m.actions(&f.core, NOW + RETRY_SECONDS, true).unwrap();
        assert!(matches!(acts[..], [Action::Work(_)]), "it asks again: {acts:?}");
    }
}
