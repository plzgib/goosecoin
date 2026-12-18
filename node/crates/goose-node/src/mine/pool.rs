//! The goose pool (07 §6, INTERFACE §4; brief PH, PW, PS, PP, PD), ported from mine/pool.py. No
//! sockets, no threads, no clock of its own: every call runs on the core thread with the core and
//! the time given, and `heard` (a peer of our chain answered lately, or the node runs alone: the
//! half of the node's `ready_to_build` that the core does not know).
//!
//! No call fails for anything a miner can send: a refusal is `Err(Refusal)` with a word of
//! INTERFACE §7, and only a fault of the node's store is a `Fault`.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use indexmap::IndexMap;
use serde_json::{json, Value};
use sha3::{Digest, Sha3_256};

use goose_rules::bigint::U512;
use goose_rules::crypto;
use goose_rules::hash::{address_of, is_reserved, Addr, Hash, VAULT};
use goose_rules::params::Params;
use goose_rules::pow::work_of_target;

use super::poolstore::{BlockInfo, PoolStore, StatsReader, VaultNote};
use super::rx::Checker;
use crate::core::Core;
use crate::net::guard::log;
use crate::{Fault, Id};

#[derive(Clone, Debug)]
pub struct PoolLimits {
    // PH-2: sign-ins
    pub signins_per_minute: usize, // for one peer address
    pub sessions_per_addr: usize,  // live; the oldest ends
    pub sessions_max: usize,       // in all; then a new one ends one (FULL_SILENT) or is refused (`busy`)
    pub sessions_per_peer: usize,  // one peer address holds at most this many (`busy`)
    pub addr_silent: u64,          // a fifth session of an address ends one silent (no work asked) this long
    pub peers_max: usize,          // peer addresses whose sign-in times are kept
    pub signin_ahead: u64,         // PH-1
    pub session_idle: u64,         // no accepted share for this long ends a session
    pub full_silent: u64,          // a full pool ends one this old that never had a share accepted
    // PW: work
    pub template_seconds: u64, // PW-1; half a block time
    pub templates_kept: usize, // PW-2
    pub shares_per_block: u64, // PW-3
    // PS: shares
    pub nonces_per_job: usize,  // PS-1
    pub hashes_per_second: u32, // PS-2, for one session
    pub bad_shares: usize,      // PS-2: this many bad shares ...
    pub bad_seconds: u64,       // ... within this long end the session and bar the peer this long
    pub bans_max: usize,
    pub check_vms: usize, // PS-4
    pub fault_files: usize,
    // PP: the split
    pub window: usize, // PP-1
    pub events_max: usize,
    pub rate_seconds: u64,
}

impl Default for PoolLimits {
    fn default() -> PoolLimits {
        PoolLimits {
            signins_per_minute: 2,
            sessions_per_addr: 4,
            sessions_max: 20_000,
            sessions_per_peer: 32,
            addr_silent: 90,
            peers_max: 65_536,
            signin_ahead: 24 * 3600,
            session_idle: 3600,
            full_silent: 600,
            template_seconds: 15,
            templates_kept: 3,
            shares_per_block: 64,
            nonces_per_job: 4096,
            hashes_per_second: 10,
            bad_shares: 20,
            bad_seconds: 600,
            bans_max: 100_000,
            check_vms: 2,
            fault_files: 8,
            window: 512,
            events_max: 1000,
            rate_seconds: 600,
        }
    }
}

/// A refusal of the pool: the word of INTERFACE §7 and a sentence.
#[derive(Debug, Clone)]
pub struct Refusal {
    pub word: &'static str,
    pub detail: String,
}

fn no<T>(word: &'static str, detail: &str) -> Result<Result<T, Refusal>, Fault> {
    Ok(Err(Refusal {
        word,
        detail: detail.into(),
    }))
}

pub type PR<T> = Result<Result<T, Refusal>, Fault>;

/// 01 §4, INTERFACE §4: ASCII(NET_ID) || ASCII("/pool"), not one of the six contexts of the rules.
pub fn signin_context(p: &Params) -> Vec<u8> {
    let mut c = p.net_id.as_bytes().to_vec();
    c.extend_from_slice(b"/pool");
    c
}

/// INTERFACE §4: CHAIN_ID || ASCII("pool-signin") || u16(len) || ASCII(pool name) || u64(expiry).
pub fn signin_message(p: &Params, name: &str, expiry: u64) -> Vec<u8> {
    let mut m = p.chain_id().to_vec();
    m.extend_from_slice(b"pool-signin");
    m.extend_from_slice(&(name.len() as u16).to_le_bytes());
    m.extend_from_slice(name.as_bytes());
    m.extend_from_slice(&expiry.to_le_bytes());
    m
}

/// INTERFACE §4: lowercase ASCII, no scheme, port, path or blank, at most 128 characters.
pub fn pool_name_ok(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 128
        && n.is_ascii()
        && n == n.to_ascii_lowercase()
        && !n.chars().any(|c| "/\\:?#@".contains(c) || c.is_whitespace())
}

pub struct Hello {
    pub session: String,
    pub extranonce: u64,
    pub until: u64,
}

pub struct Work {
    pub job: String,
    pub header: Vec<u8>,
    pub target: Hash,
    pub share_target: Hash,
    pub height: u64,
}

/// A gap between two shares of a session longer than this is not counted as time at work.
pub const ACTIVE_GAP: u64 = 120;

/// Addresses whose last share time is kept in memory (cleared when full: a miner then loses one gap).
const ADDR_LAST_MAX: usize = 10_000;

pub const STATS_CACHE: u64 = 15;

/// The most miners `/pool/stats` lists (those with the most shares).
pub const STATS_MINERS: usize = 200;

/// The tip as the pool last saw it (issue 147): its height, what the vault held and the reward of the next block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeenTip {
    pub id: Id,
    pub height: u64,
    pub vault: u64,
    pub reward: u64,
}

/// A read-only look at a payout day (spec 03 sections 2.5, 4.1 and 4.9; no rule of the chain is touched). The new tip
/// (`height`, `vault` now) follows `prev` by one block, on a payout day (`height % day_blocks == 0`): that block gave
/// the vault its part of the reward `prev.reward` (what is left after the 1% to the dev wallet, the 30% to the goose
/// pool and the 20% to the miners; the rounding dust of the members' division is ignored, so the figure can be off by
/// a few base units), and took the set-aside out. Set-aside = what the vault should hold without the payout, less
/// what it holds. 0 means no payout that day. Any other step (a skipped block, a reorg to another branch, a day_blocks of 0) gives none.
pub fn vault_note(dev_share: bool, prev: Option<SeenTip>, height: u64, parent: Option<Id>, vault: u64, day_blocks: u64, now: u64) -> Option<VaultNote> {
    let prev = prev?;
    // the new tip must be the child of the tip seen before (a reorg to another branch gives none)
    if parent != Some(prev.id) || day_blocks == 0 || prev.height.checked_add(1) != Some(height) || !height.is_multiple_of(day_blocks) {
        return None;
    }
    let dev = goose_rules::block::dev_part(prev.reward, dev_share);
    let rest = prev.reward - dev;
    let gain = rest - rest * 3 / 10 - rest / 5;
    let set_aside = prev.vault.saturating_add(gain).saturating_sub(vault);
    Some(VaultNote {
        height,
        time: now,
        set_aside,
    })
}

pub struct Status {
    pub members: usize,
    pub shares: usize,
    pub hashrate: f64,
    /// Each miner's share of `hashrate`: the work of its accepted shares over the same recent span.
    pub rates: Vec<(Addr, f64)>,
    pub blocks_found: u64,
    pub sessions: usize,
    pub faults: u64,
    pub window: Vec<(Addr, usize)>,
    /// The reward of the next block (base units), as of the last template; 0 before the first.
    pub reward: u64,
    /// Whether this network's dev wallet takes its share of each reward (DEV_SHARE, 06 §1).
    pub dev_share: bool,
    /// An estimate of the next block's split: the miners that would be paid and their weights (PP-3, PP-4).
    pub pay: Vec<(Addr, u64)>,
    /// What the vault set aside at the last payout day the pool saw (none before one).
    pub vault: Option<VaultNote>,
}

struct Session {
    id: String,
    addr: Addr,
    xn: u64,
    peer: String,
    until: u64,
    last: u64,    // work asked for
    last_ok: u64, // share accepted
    digest: (String, Hash),
    bad: VecDeque<u64>,
    jobs: HashMap<u64, Vec<u64>>, // template id -> the sorted nonces handed in (PS-1)
    rate_sec: u64,
    rate_n: u32,
    shares: u64,
    checking: u32, // shares begun and not yet counted or given back
    order: u64,    // the pool's count of sign-ins when it signed in
}

struct Template {
    tid: u64,
    tip_id: Id,
    height: u64,
    base: Vec<u8>,
    body: Vec<u8>,
    target: Hash,
    share: Hash,
    built: u64,
}

/// A share whose checks passed and whose hash is still to be made (off the core thread).
pub struct PendingShare {
    sid: String,
    tid: u64,
    pub height: u64,
    pub hdr: Vec<u8>,
    nonce: u64,
    addr: Addr,
    peer: String,
    target: Hash,
    share: Hash,
    tip: Id,
}

impl PendingShare {
    /// The hash is a block's (P-3): its step 3 goes ahead of other entries, so a busy node does not
    /// lose it.
    pub fn is_block(&self, h: &Hash) -> bool {
        h[..] <= self.target[..]
    }
}

pub struct Pool {
    params: Arc<Params>,
    pub operator: Addr,
    pub name: String,
    pub lim: PoolLimits,
    ctx: Vec<u8>,
    checker: Checker,
    spare: Vec<Checker>, // checkers back from shares hashed off the core thread
    made: usize,
    store: PoolStore,
    data_dir: PathBuf,
    win: VecDeque<(i64, Addr)>, // (seq, addr), oldest first
    pub blocks_found: u64,
    sessions: HashMap<String, Session>,
    // a full pool has no session to end for a newcomer before this time
    room_at: u64,
    signins: u64,
    by_addr: HashMap<Addr, Vec<String>>, // oldest first
    cache: HashMap<(String, Hash), String>,
    by_peer: HashMap<String, usize>,
    peers: HashMap<String, Vec<u64>>, // the times of the last sign-ins of a peer address
    bans: IndexMap<String, u64>,      // peer -> time until which it may not sign in
    tpls: Vec<Template>,              // the templates of the current tip, oldest first
    tid: u64,
    xn: u64,
    events: Vec<Value>,
    pub block_id: Option<Id>,
    rate: VecDeque<(u64, f64, Addr)>, // (time, work, miner) of accepted shares
    last_prune: u64,
    pub faults: u64,
    pub template_faults: u64,
    pub hashes: u64,
    heard: bool,
    /// The last answer of `/pool/stats` and its time: asked again within STATS_CACHE seconds, it is reused.
    pub stats_cache: Option<(u64, Value)>,
    reward: u64, // of the next block, as of the last `refresh`
    addr_last: HashMap<Addr, u64>,
    /// The split of the newest template: what a block found now pays the miners (empty before the first template).
    last_split: Vec<(Addr, u32)>,
    seen: Option<SeenTip>,
    vault_last: Option<VaultNote>,
}

fn random_bits(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b).expect("random numbers from the system");
    b
}

fn be32(x: &U512) -> Hash {
    x.to_be32().expect("below 2^256")
}

fn to_f64(x: &U512) -> f64 {
    x.to_be_min().iter().fold(0.0, |a, &b| a * 256.0 + b as f64)
}

impl Pool {
    pub fn open(
        params: Arc<Params>,
        operator: Addr,
        data_dir: &Path,
        name: &str,
        lim: PoolLimits,
        first_extranonce: Option<u64>,
    ) -> Result<Pool, Fault> {
        if is_reserved(&operator) {
            return Err(Fault("the operator's address must be a plain address".into()));
        }
        if !pool_name_ok(name) {
            return Err(Fault(
                "the pool name is lowercase, with no scheme, port, path or blank (INTERFACE §4)".into(),
            ));
        }
        let store = PoolStore::open(data_dir, &params.chain_id(), lim.window)?;
        let (rows, blocks_found) = store.load()?;
        let vault_last = store.get_vault_last().unwrap_or_else(|e| {
            log::error(&format!("the pool cannot read its vault note: {}", e.0)); // optional: the pool opens without it
            None
        });
        let xn = first_extranonce.unwrap_or_else(|| u64::from_le_bytes(random_bits(8).try_into().unwrap()));
        Ok(Pool {
            ctx: signin_context(&params),
            checker: Checker::new(params.clone(), lim.check_vms),
            spare: Vec::new(),
            made: 0,
            store,
            data_dir: data_dir.to_path_buf(),
            win: rows.into_iter().collect(),
            blocks_found,
            sessions: HashMap::new(),
            room_at: 0,
            signins: 0,
            by_addr: HashMap::new(),
            cache: HashMap::new(),
            by_peer: HashMap::new(),
            peers: HashMap::new(),
            bans: IndexMap::new(),
            tpls: Vec::new(),
            tid: 0,
            xn,
            events: Vec::new(),
            block_id: None,
            rate: VecDeque::new(),
            last_prune: 0,
            faults: 0,
            template_faults: 0,
            hashes: 0,
            heard: false,
            stats_cache: None,
            reward: 0,
            addr_last: HashMap::new(),
            last_split: Vec::new(),
            seen: None,
            vault_last,
            params,
            operator,
            name: name.to_string(),
            lim,
        })
    }

    fn ready(&self, core: &Core) -> bool {
        self.heard && core.ready()
    }

    pub fn set_heard(&mut self, heard: bool) {
        self.heard = heard;
    }

    fn event(&mut self, e: Value) {
        if self.events.len() < self.lim.events_max {
            self.events.push(e);
        }
    }

    fn end(&mut self, sid: &str, why: &str, now: u64) {
        let Some(s) = self.sessions.remove(sid) else { return };
        if let Some(row) = self.by_addr.get_mut(&s.addr) {
            row.retain(|x| x != sid);
            if row.is_empty() {
                self.by_addr.remove(&s.addr);
            }
        }
        if self.cache.get(&s.digest).is_some_and(|x| x == sid) {
            self.cache.remove(&s.digest);
        }
        let n = self.by_peer.get(&s.peer).copied().unwrap_or(1).saturating_sub(1);
        if n > 0 {
            self.by_peer.insert(s.peer.clone(), n);
        } else {
            self.by_peer.remove(&s.peer);
        }
        self.event(
            json!({"kind": "session_end", "session": s.id, "addr": crate::hex(&s.addr), "why": why, "time": now}),
        );
    }

    /// The session, if it lives (an expired one ends here) and, when `peer` is given, belongs to that peer.
    fn live_for_peer(&mut self, session: &str, peer: Option<&str>, now: u64) -> Option<String> {
        if session.len() > 64 {
            return None;
        }
        let s = self.sessions.get(session)?;
        if peer.is_some_and(|p| s.peer != p) {
            return None;
        }
        if now >= s.until || now.saturating_sub(s.last_ok) >= self.lim.session_idle {
            self.end(session, "expired", now);
            return None;
        }
        Some(session.to_string())
    }

    // ------------------------------------------------------------------ sign-in (PH)
    pub fn hello(
        &mut self,
        core: &mut Core,
        addr: Addr,
        pk: &[u8],
        expiry: u64,
        sig: &[u8],
        peer: &str,
        now: u64,
        heard: bool,
    ) -> PR<Hello> {
        let _ = core;
        self.heard = heard;
        if pk.len() != crypto::PK_BYTES || sig.len() != crypto::SIG_BYTES {
            return no("bad_request", "the sign-in is not in the form of INTERFACE §4");
        }
        if is_reserved(&addr) {
            return no("not_allowed", "this address cannot be paid"); // PH-1
        }
        if expiry <= now {
            return no("bad_request", "the sign-in has run out");
        }
        if expiry > now.saturating_add(self.lim.signin_ahead) {
            return no("bad_request", "the sign-in is valid for more than 24 hours");
        }
        if self.bans.get(peer).copied().unwrap_or(0) > now {
            return no("not_allowed", "this peer address is barred for a while");
            // P-1: a peer, never an address
        }
        if address_of(pk) != addr {
            return no("not_allowed", "the key is not the key of this address"); // PH-1: A(pk) == addr
        }
        let mut d = Sha3_256::new();
        d.update(addr);
        d.update(expiry.to_le_bytes());
        d.update(sig);
        let key = (peer.to_string(), <Hash>::from(d.finalize()));
        if let Some(sid) = self.cache.get(&key) {
            if let Some(s) = self.sessions.get(sid) {
                if now < s.until {
                    return Ok(Ok(signed(s))); // PH-3: only to the peer that opened it
                }
            }
        }
        let row: Vec<String> = self.by_addr.get(&addr).cloned().unwrap_or_default();
        let mut evict = None;
        let mut full = false;
        if row.len() >= self.lim.sessions_per_addr {
            // P-1: only one silent for 90 s may be ended
            let oldest = row.iter().min_by_key(|x| self.sessions[*x].last).unwrap().clone();
            if now.saturating_sub(self.sessions[&oldest].last) < self.lim.addr_silent {
                return no("busy", "this address holds all the sessions it may");
            }
            evict = Some(oldest);
        } else if self.sessions.len() >= self.lim.sessions_max {
            if now < self.room_at {
                return no("busy", "the pool has all the sessions it can hold"); // PH-2, before the check
            }
            full = true;
        }
        // P-2; also when a session of another peer is replaced (review of 2026-12-02: the Python skips it)
        let own = evict.as_ref().is_some_and(|e| self.sessions[e].peer == peer);
        if !own && self.by_peer.get(peer).copied().unwrap_or(0) >= self.lim.sessions_per_peer {
            return no("busy", "this peer address holds all the sessions it may");
            // P-2
        }
        if !self.peer_budget(peer, now) {
            return no("too_many", "too many sign-ins from this address"); // PH-2
        }
        if !crypto::verify(pk, &signin_message(&self.params, &self.name, expiry), &self.ctx, sig) {
            return no("not_allowed", "the signature is not valid for this pool");
            // PH-1
        }
        // after the check, so that a forged sign-in never costs a look at every session
        let room = if full {
            match self.room(now) {
                Some(x) => Some(x),
                None => return no("busy", "the pool has all the sessions it can hold"),
            }
        } else {
            None
        };
        if let Some(e) = evict {
            self.end(&e, "replaced", now);
        }
        if let Some(e) = room {
            self.end(&e, "pool_full", now);
        }
        self.xn = self.xn.wrapping_add(1); // PH-4: a counter, so never twice
        let sid = crate::hex(&random_bits(16));
        let s = Session {
            id: sid.clone(),
            addr,
            xn: self.xn,
            peer: peer.to_string(),
            until: expiry,
            last: now,
            last_ok: now,
            digest: key.clone(),
            bad: VecDeque::new(),
            jobs: HashMap::new(),
            rate_sec: u64::MAX,
            rate_n: 0,
            shares: 0,
            checking: 0,
            order: self.signins,
        };
        self.signins += 1;
        let out = signed(&s);
        self.sessions.insert(sid.clone(), s);
        self.by_addr.entry(addr).or_default().push(sid.clone());
        *self.by_peer.entry(peer.to_string()).or_insert(0) += 1;
        self.cache.insert(key, sid);
        Ok(Ok(out))
    }

    /// PH-2: the times of the last sign-ins of a peer address within a minute are all that is kept.
    fn peer_budget(&mut self, peer: &str, now: u64) -> bool {
        let q: Vec<u64> = self
            .peers
            .get(peer)
            .map(|q| q.iter().copied().filter(|&t| t + 60 > now).collect())
            .unwrap_or_default();
        if q.len() >= self.lim.signins_per_minute {
            return false;
        }
        if q.is_empty() && !self.peers.contains_key(peer) && self.peers.len() >= self.lim.peers_max {
            self.prune_peers(now);
            if self.peers.len() >= self.lim.peers_max {
                return false;
            }
        }
        let mut q = q;
        q.push(now);
        self.peers.insert(peer.to_string(), q);
        true
    }

    /// A full pool makes room for a newcomer only by ending a session that has never had a share
    /// accepted, once it is FULL_SILENT old: the oldest, the earlier sign-in first, and none whose
    /// share is being checked. Asking for work does not count: it costs nothing. A session with an
    /// accepted share ends only by SESSION_IDLE, as before; and the shares of a session stay in the
    /// window, which counts by address, whatever ends it.
    fn room(&mut self, now: u64) -> Option<String> {
        let full_silent = self.lim.full_silent;
        // without a share, `last_ok` is the time of the sign-in
        let never = || self.sessions.values().filter(|s| s.shares == 0);
        let quiet = never()
            .filter(|s| s.checking == 0 && now.saturating_sub(s.last_ok) >= full_silent)
            .min_by_key(|s| (s.last_ok, s.order))
            .map(|s| s.id.clone());
        if quiet.is_none() {
            // none can be ended before the oldest of them, or one that signs in from now on, is
            // FULL_SILENT old: until then a newcomer is refused before its check
            let oldest = never().map(|s| s.last_ok).min().unwrap_or(now);
            self.room_at = oldest.saturating_add(full_silent);
        }
        quiet
    }

    fn prune_peers(&mut self, now: u64) {
        self.peers.retain(|_, q| q.last().is_some_and(|&t| t + 60 > now));
    }

    // ------------------------------------------------------------------ templates (PW-1, PW-2)
    /// The window's counts: addr -> (shares, first seq).
    fn window_counts(&self) -> HashMap<Addr, (u64, i64)> {
        let mut counts: HashMap<Addr, (u64, i64)> = HashMap::new();
        for (seq, a) in &self.win {
            let e = counts.entry(*a).or_insert((0, *seq));
            e.0 += 1;
        }
        counts
    }

    /// The split a block found now pays, for `/pool/stats`: the newest template's own split (so the newcomers PP-2
    /// leaves out are not counted). Before the first template, or when the core refused the split and the block
    /// pays the operator alone, it is an estimate without the core: the window's miners by share count (ties by
    /// first share, as `split` does) cut to MAX_SPLIT, each with its weight.
    fn pay_estimate(&self) -> Vec<(Addr, u64)> {
        if !self.last_split.is_empty() {
            return self.last_split.iter().map(|(a, w)| (*a, *w as u64)).collect();
        }
        let p = &self.params;
        let counts = self.window_counts();
        let mut all: Vec<Addr> = counts.keys().copied().collect();
        all.sort_by_key(|a| (std::cmp::Reverse(counts[a].0), counts[a].1));
        all.truncate(p.max_split as usize);
        all.into_iter()
            .map(|a| (a, counts[&a].0.clamp(1, p.max_weight.max(1))))
            .collect()
    }

    /// The reward of the next block on this tip (the formula of `next_reward` in `GET /status`).
    fn reward_of(&self, core: &Core) -> u64 {
        let p = &self.params;
        p.max_supply.saturating_sub(core.tip.state.mined) / p.emission_k.max(1)
    }

    /// PP-1 to PP-4: the members of the next block from the window.
    fn split(&self, core: &Core) -> Vec<(Addr, u32)> {
        let p = &self.params;
        let counts = self.window_counts();
        let mut known: Vec<Addr> = Vec::new();
        let mut new: Vec<Addr> = Vec::new();
        for a in counts.keys() {
            if core.knows(a) {
                known.push(*a);
            } else {
                new.push(*a);
            }
        }
        new.sort_by_key(|a| counts[a].1);
        new.truncate(p.max_new_members as usize); // PP-2: the oldest newcomers go in, the rest wait
        let mut chosen = known;
        chosen.extend(new);
        if chosen.len() > p.max_split as usize {
            chosen.sort_by_key(|a| (std::cmp::Reverse(counts[a].0), counts[a].1)); // PP-3
            chosen.truncate(p.max_split as usize);
        }
        let mut out: Vec<(Addr, u32)> = chosen
            .into_iter()
            .map(|a| (a, counts[&a].0.clamp(1, p.max_weight.max(1)) as u32))
            .collect();
        out.sort();
        out
    }

    /// The one template for all sessions: new when the tip changed and at most every TEMPLATE_SECONDS.
    fn refresh(&mut self, core: &mut Core, now: u64) -> Result<(), Fault> {
        let tip = core.tip.clone();
        let vault = tip.state.balance(&VAULT);
        let parent = goose_rules::codec::Header::decode(&tip.header).ok().map(|h| h.prev);
        if let Some(n) = vault_note(self.params.dev_share, self.seen, tip.height, parent, vault, self.params.day_blocks, now) {
            self.vault_last = Some(n);
            if let Err(e) = self.store.put_vault_last(&n) {
                // a note only: the pool goes on without it
                log::error(&format!("the pool cannot note the vault's set-aside: {}", e.0));
            }
        }
        self.reward = self.reward_of(core);
        self.seen = Some(SeenTip {
            id: tip.id,
            height: tip.height,
            vault,
            reward: self.reward,
        });
        if self.tpls.last().is_some_and(|t| t.tip_id != tip.id) {
            self.tpls.clear();
        }
        if !self.ready(core) {
            return Ok(()); // PW-4: nothing new while the node is not in step
        }
        if core.not_yet(now) {
            return Ok(()); // 07 §3: no new work before the clock reaches the tip's time
        }
        if let Some(t) = self.tpls.last() {
            // a clock that went back does not rebuild at every call (review of 2026-12-02)
            if now.abs_diff(t.built) < self.lim.template_seconds {
                return Ok(());
            }
        }
        let mut split = self.split(core);
        let mut t = core.template(self.operator, &split, now, 0)?;
        if t.code.is_some() && !split.is_empty() {
            log::error(&format!(
                "the core refused the split ({}): the block pays the operator alone",
                t.code.clone().unwrap_or_default()
            ));
            self.template_faults += 1;
            split.clear();
            t = core.template(self.operator, &split, now, 0)?;
        }
        self.last_split = split.clone();
        let (Some(hdr), Some(body)) = (t.header, t.body) else {
            log::error(&format!("no template: {}", t.code.unwrap_or_default()));
            self.template_faults += 1;
            return Ok(());
        };
        if let Some(last) = self.tpls.last_mut() {
            // the same bytes as the last template (a quiet pool, a header time held at parent + 1): no
            // new job id, so one (extranonce, nonce) cannot be handed in on two jobs (review of 2026-12-02)
            if last.base == hdr && last.body == body {
                last.built = now;
                return Ok(());
            }
        }
        self.tid += 1;
        let mut target = [0u8; 32];
        target.copy_from_slice(&hdr[50..82]);
        let limit = U512::from_be32(&self.params.pow_limit);
        let share = U512::from_be32(&target).mul_u64(self.lim.shares_per_block).min(limit); // PW-3
        self.tpls.push(Template {
            tid: self.tid,
            tip_id: tip.id,
            height: tip.height + 1,
            base: hdr,
            body,
            target,
            share: be32(&share),
            built: now,
        });
        let keep = self.lim.templates_kept;
        if self.tpls.len() > keep {
            self.tpls.drain(..self.tpls.len() - keep);
        }
        Ok(())
    }

    fn header(t: &Template, xn: u64, nonce: u64) -> Vec<u8> {
        let mut h = t.base[..178].to_vec();
        h.extend_from_slice(&xn.to_le_bytes());
        h.extend_from_slice(&nonce.to_le_bytes());
        h
    }

    /// Who a live session belongs to, and whether that address has handed in an accepted share in any of its
    /// live sessions: what the report desk asks of a sender (a report needs a session; one that has done work
    /// counts for more).
    pub fn who_is(&mut self, session: &str, now: u64) -> Option<(Addr, bool)> {
        self.who_is_opt(session, None, now)
    }

    pub fn who_is_for_peer(&mut self, session: &str, peer: &str, now: u64) -> Option<(Addr, bool)> {
        self.who_is_opt(session, Some(peer), now)
    }

    fn who_is_opt(&mut self, session: &str, peer: Option<&str>, now: u64) -> Option<(Addr, bool)> {
        let sid = self.live_for_peer(session, peer, now)?;
        let addr = self.sessions.get(&sid)?.addr;
        let proven = self
            .by_addr
            .get(&addr)
            .is_some_and(|ids| ids.iter().any(|i| self.sessions.get(i).is_some_and(|s| s.shares > 0)));
        Some((addr, proven))
    }

    // ------------------------------------------------------------------ work (PW)
    pub fn work(&mut self, core: &mut Core, session: &str, now: u64, heard: bool) -> PR<Work> {
        self.work_opt(core, session, None, now, heard)
    }

    pub fn work_for_peer(
        &mut self,
        core: &mut Core,
        session: &str,
        peer: &str,
        now: u64,
        heard: bool,
    ) -> PR<Work> {
        self.work_opt(core, session, Some(peer), now, heard)
    }

    fn work_opt(
        &mut self,
        core: &mut Core,
        session: &str,
        peer: Option<&str>,
        now: u64,
        heard: bool,
    ) -> PR<Work> {
        self.heard = heard;
        let Some(sid) = self.live_for_peer(session, peer, now) else {
            return no("no_session", "sign in again");
        };
        let xn = {
            let s = self.sessions.get_mut(&sid).unwrap();
            s.last = now;
            s.xn
        };
        self.refresh(core, now)?;
        if self.ready(core) && core.not_yet(now) {
            // 07 §3: plain "not yet", the same word as not ready (a member retries on it)
            return no("not_ready", "not yet: the clock has not reached the time of the last block");
        }
        if !self.ready(core) || self.tpls.is_empty() {
            return no("not_ready", "the node is not in step with the chain"); // PW-4
        }
        let t = self.tpls.last().unwrap();
        Ok(Ok(Work {
            job: format!("{:x}.{}", t.tid, sid),
            header: Self::header(t, xn, 0),
            target: t.target,
            share_target: t.share,
            height: t.height,
        }))
    }

    // ------------------------------------------------------------------ shares (PS)
    /// A share in one call: the checks, the hash, the count. The node's /pool/share does the same in
    /// three steps ([`Pool::share_begin`], the hash on the caller's own thread, [`Pool::share_end`]) so
    /// that the proof-of-work hash never runs on the core thread (R5: many sessions handing in bad
    /// shares cannot keep the core busy).
    pub fn share(&mut self, core: &mut Core, session: &str, job: &str, nonce: u64, now: u64, heard: bool) -> PR<bool> {
        let p = match self.share_begin(core, session, job, nonce, now, heard)? {
            Ok(p) => p,
            Err(r) => return Ok(Err(r)),
        };
        let h = match self.checker.hash(&p.hdr, p.height) {
            Ok(h) => h, // PS-1, last: the one proof-of-work hash
            Err(e) => {
                log::error(&format!("the pool cannot check a share: {e}"));
                self.share_undo(&p);
                return no("busy", "the pool cannot check shares now");
            }
        };
        self.share_end(core, p, h, now)
    }

    /// Everything about a share that comes before its hash (PS-1 up to the hash, PS-2's rate). The
    /// nonce is counted as handed in from here on, so it cannot be handed in twice while it is hashed.
    pub fn share_begin(
        &mut self,
        core: &mut Core,
        session: &str,
        job: &str,
        nonce: u64,
        now: u64,
        heard: bool,
    ) -> PR<PendingShare> {
        self.share_begin_opt(core, session, None, job, nonce, now, heard)
    }

    pub fn share_begin_for_peer(
        &mut self,
        core: &mut Core,
        session: &str,
        peer: &str,
        job: &str,
        nonce: u64,
        now: u64,
        heard: bool,
    ) -> PR<PendingShare> {
        self.share_begin_opt(core, session, Some(peer), job, nonce, now, heard)
    }

    fn share_begin_opt(
        &mut self,
        core: &mut Core,
        session: &str,
        peer: Option<&str>,
        job: &str,
        nonce: u64,
        now: u64,
        heard: bool,
    ) -> PR<PendingShare> {
        self.heard = heard;
        let Some(sid) = self.live_for_peer(session, peer, now) else {
            return no("no_session", "sign in again");
        }; // PS-1, first
        self.refresh(core, now)?;
        let Some(ti) = self.job_index(core, &sid, job) else {
            return no("old_job", "ask for work again");
        };
        let (tid, height) = (self.tpls[ti].tid, self.tpls[ti].height);
        let live: Vec<u64> = self.tpls.iter().map(|t| t.tid).collect();
        let lim = self.lim.clone();
        let s = self.sessions.get_mut(&sid).unwrap();
        if !s.jobs.contains_key(&tid) {
            s.jobs.retain(|k, _| live.contains(k)); // nonce sets for the valid templates only
            s.jobs.insert(tid, Vec::new());
        }
        let seen = s.jobs.get_mut(&tid).unwrap();
        let i = match seen.binary_search(&nonce) {
            Ok(_) => return no("duplicate", "this nonce was handed in already"),
            Err(i) => i,
        };
        if seen.len() >= lim.nonces_per_job {
            return no("duplicate", "this nonce was handed in already");
        }
        if s.rate_sec != now {
            s.rate_sec = now; // PS-2: at most 10 hashes a second for a session
            s.rate_n = 0;
        }
        if s.rate_n >= lim.hashes_per_second {
            return no("too_many", "too many shares a second");
        }
        s.rate_n += 1;
        s.checking += 1;
        seen.insert(i, nonce);
        let (xn, addr, peer) = (s.xn, s.addr, s.peer.clone());
        let hdr = Self::header(&self.tpls[ti], xn, nonce);
        let t = &self.tpls[ti];
        Ok(Ok(PendingShare {
            sid,
            tid,
            height,
            hdr,
            nonce,
            addr,
            peer,
            target: t.target,
            share: t.share,
            tip: t.tip_id,
        }))
    }

    /// A share whose hash or last step never ran is not counted as handed in: its nonce can be
    /// handed in again.
    pub fn share_undo(&mut self, p: &PendingShare) {
        self.checked(&p.sid);
        self.unrecord(&p.sid, p.tid, p.nonce);
    }

    fn checked(&mut self, sid: &str) {
        if let Some(s) = self.sessions.get_mut(sid) {
            s.checking = s.checking.saturating_sub(1);
        }
    }

    fn unrecord(&mut self, sid: &str, tid: u64, nonce: u64) {
        if let Some(seen) = self.sessions.get_mut(sid).and_then(|s| s.jobs.get_mut(&tid)) {
            if let Ok(i) = seen.binary_search(&nonce) {
                seen.remove(i);
            }
        }
    }

    /// The share's hash, made off the core thread with a checker from [`Pool::take_checker`].
    pub fn share_end(&mut self, core: &mut Core, p: PendingShare, h: Hash, now: u64) -> PR<bool> {
        let PendingShare {
            sid,
            tid,
            height,
            hdr,
            nonce,
            addr,
            peer,
            target,
            share,
            tip,
        } = p;
        let lim = self.lim.clone();
        if !self.sessions.contains_key(&sid) {
            return no("no_session", "sign in again"); // ended (or barred) while the hash was made
        }
        self.checked(&sid);
        // the template, if it is still current: a block is offered only on it
        let ti = self.tpls.iter().position(|t| t.tid == tid && t.tip_id == tip && tip == core.tip.id);
        self.hashes += 1;
        if h[..] > share[..] {
            // PS-2: a bad share
            let s = self.sessions.get_mut(&sid).unwrap();
            s.bad.push_back(now);
            while s.bad.front().is_some_and(|&t| t + lim.bad_seconds <= now) {
                s.bad.pop_front();
            }
            if s.bad.len() >= lim.bad_shares {
                if self.bans.len() >= lim.bans_max {
                    self.bans.shift_remove_index(0);
                }
                self.bans.insert(peer.clone(), now + lim.bad_seconds); // P-1: the peer that opened it, not the address
                                                                       // every session of that peer ends with it, so a barred peer's other sessions cannot go on
                                                                       // making the pool hash (review of 2026-12-02; the Python ends only this one)
                let theirs: Vec<String> = self
                    .sessions
                    .values()
                    .filter(|x| x.peer == peer)
                    .map(|x| x.id.clone())
                    .collect();
                for x in theirs {
                    self.end(&x, "bad_shares", now);
                }
            }
            return no("low_share", "the hash does not meet the share target");
        }
        // the share's work and its worth in blocks, and the reward, all before the block moves the tip
        let share_work = to_f64(&work_of_target(&U512::from_be32(&share)));
        let expected = share_work / to_f64(&work_of_target(&U512::from_be32(&target))).max(1.0);
        let reward = self.reward_of(core);
        let mut taken = false;
        if let Some(ti) = ti.filter(|_| h[..] <= target[..] && self.ready(core)) {
            taken = self.offer(core, ti, &hdr, addr, now)?; // PS-3, P-3: no block while not ready
        }
        // time at work for `/pool/stats`: the gap since this address's last share (all its sessions count once)
        // when it is at most ACTIVE_GAP, else none
        let active = self
            .addr_last
            .get(&addr)
            .map_or(0, |t| Some(now.saturating_sub(*t)).filter(|g| *g <= ACTIVE_GAP).unwrap_or(0));
        // PP-5: share and block count in one commit. A failed write is answered `busy` and the node goes
        // on, as at the Python's border: nothing of the share was written, and its nonce can be handed
        // in again. A block the core has taken is still announced, as it is on the chain whatever the
        // pool's file says; its share is then not in the window, and the block count on disk stays one
        // behind the count of this run
        let seq = match self.store.add_share(
            &addr,
            now,
            taken.then_some(BlockInfo { height, reward }),
            active,
            share_work,
            expected,
        ) {
            Ok(s) => {
                if self.addr_last.len() >= ADDR_LAST_MAX {
                    self.addr_last.clear();
                }
                self.addr_last.insert(addr, now);
                Some(s)
            }
            Err(e) => {
                log::error(&format!("the pool could not write a share: {}", e.0));
                if !taken {
                    self.unrecord(&sid, tid, nonce);
                    return no("busy", "the pool cannot write its shares now");
                }
                self.faults += 1; // no pool_blocks row and no round reset either: the next block's effort then counts both rounds
                log::error(&format!(
                    "the pool found the block at height {height} but could not write it or its share; the block is announced"
                ));
                None
            }
        };
        if let Some(seq) = seq {
            if self.win.len() >= self.lim.window {
                self.win.pop_front();
            }
            self.win.push_back((seq, addr)); // in the window before the next template
        }
        if taken {
            self.blocks_found += 1;
            let bid = self.block_id.map(|b| crate::hex(&b));
            self.event(json!({"kind": "block", "height": height, "id": bid, "addr": crate::hex(&addr), "time": now}));
            self.refresh(core, now)?;
        }
        if let Some(s) = self.sessions.get_mut(&sid) {
            s.shares += 1;
            s.last_ok = now;
        }
        self.rate.push_back((now, share_work, addr));
        if self.rate.len() > 20_000 {
            self.rate.pop_front();
        }
        Ok(Ok(taken))
    }

    /// A checker for one share's hash off the core thread: at most `check_vms` of them are out at
    /// once (07 §5: a fixed number of VMs, whatever the number of sessions); None means busy.
    pub fn take_checker(&mut self) -> Option<Checker> {
        if let Some(c) = self.spare.pop() {
            return Some(c);
        }
        if self.made < self.lim.check_vms.max(1) {
            self.made += 1;
            return Some(Checker::new(self.params.clone(), 1));
        }
        None
    }

    pub fn give_checker(&mut self, c: Checker) {
        self.spare.push(c);
    }

    pub fn lost_checker(&mut self) {
        self.made = self.made.saturating_sub(1);
    }

    /// A job id names (template, session); only the last TEMPLATES_KEPT templates of the tip are current.
    fn job_index(&self, core: &Core, sid: &str, job: &str) -> Option<usize> {
        if job.len() > 80 {
            return None;
        }
        let (a, b) = job.split_once('.')?;
        if b != sid || a.is_empty() || !a.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let tid = u64::from_str_radix(a, 16).ok()?;
        self.tpls.iter().position(|t| t.tid == tid && t.tip_id == core.tip.id)
    }

    /// The block goes to the core; true only when the core took it.
    fn offer(&mut self, core: &mut Core, ti: usize, hdr: &[u8], addr: Addr, now: u64) -> Result<bool, Fault> {
        let mut blk = hdr.to_vec();
        blk.extend_from_slice(&self.tpls[ti].body);
        let res = core.offer_block(&None, &blk, now)?;
        if res.status == "accepted" || res.status == "known" {
            self.block_id = res.id;
            return Ok(true);
        }
        self.faults += 1; // a fault of the pool, not of the miner
        let height = self.tpls[ti].height;
        log::error(&format!(
            "the core refused a block of the pool: {} {}, height {}, header {}",
            res.status,
            res.code.clone().unwrap_or_default(),
            height,
            crate::hex(hdr)
        ));
        self.keep_fault(&blk);
        self.event(
            json!({"kind": "block_fault", "height": height, "status": res.status, "code": res.code,
                          "addr": crate::hex(&addr), "time": now}),
        );
        Ok(false)
    }

    fn keep_fault(&self, blk: &[u8]) {
        let d = self.data_dir.join("faults");
        let r = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&d)?;
            let mut names: Vec<String> = std::fs::read_dir(&d)?
                .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
                .collect();
            names.sort();
            let keep = self.lim.fault_files.saturating_sub(1);
            let cut = names.len().saturating_sub(keep);
            for n in &names[..cut] {
                std::fs::remove_file(d.join(n))?;
            }
            std::fs::write(d.join(format!("{:06}.block", self.faults)), blk)
        })();
        if let Err(e) = r {
            log::error(&format!("a refused block could not be kept: {e}"));
        }
    }

    // ------------------------------------------------------------------ tick and status
    pub fn tick(&mut self, core: &mut Core, now: u64, heard: bool) -> Result<Vec<Value>, Fault> {
        self.heard = heard;
        let idle = self.lim.session_idle;
        let gone: Vec<String> = self
            .sessions
            .values()
            .filter(|s| now >= s.until || now.saturating_sub(s.last_ok) >= idle)
            .map(|s| s.id.clone())
            .collect();
        for sid in gone {
            self.end(&sid, "expired", now);
        }
        if now.wrapping_sub(self.last_prune) >= 10 || now < self.last_prune {
            self.last_prune = now;
            self.prune_peers(now);
            self.bans.retain(|_, t| *t > now);
        }
        self.refresh(core, now)?;
        Ok(std::mem::take(&mut self.events))
    }

    /// `with_rates` also splits the recent speed per miner (only `/pool/stats` needs that).
    pub fn status(&mut self, now: u64, with_rates: bool) -> Status {
        let span_start = now.saturating_sub(self.lim.rate_seconds);
        while self
            .rate
            .front()
            .is_some_and(|r| r.0 <= span_start && now >= self.lim.rate_seconds)
        {
            self.rate.pop_front();
        }
        let mut rate = 0.0;
        let mut rates: HashMap<Addr, f64> = HashMap::new();
        if self.rate.len() >= 2 {
            let span = now.saturating_sub(self.rate[0].0).max(1) as f64;
            rate = self.rate.iter().map(|r| r.1).sum::<f64>() / span;
            for r in self.rate.iter().filter(|_| with_rates) {
                *rates.entry(r.2).or_insert(0.0) += r.1 / span;
            }
        }
        let mut rates: Vec<(Addr, f64)> = rates.into_iter().collect();
        rates.sort_by_key(|r| r.0);
        let mut counts: HashMap<Addr, usize> = HashMap::new();
        for (_, a) in &self.win {
            *counts.entry(*a).or_insert(0) += 1;
        }
        let mut window: Vec<(Addr, usize)> = counts.into_iter().collect();
        window.sort();
        Status {
            members: window.len(),
            shares: self.win.len(),
            hashrate: rate,
            rates,
            blocks_found: self.blocks_found,
            sessions: self.sessions.len(),
            faults: self.faults,
            window,
            reward: self.reward,
            dev_share: self.params.dev_share,
            pay: if with_rates { self.pay_estimate() } else { Vec::new() },
            vault: self.vault_last,
        }
    }

    /// What `GET /pool/stats` needs from memory, and the reader that scans the file (outside the pool's lock).
    pub fn stats_parts(&mut self, now: u64) -> (Status, StatsReader) {
        (self.status(now, true), self.store.reader().with_dev_share(self.params.dev_share))
    }

    pub fn store_ok(&self) -> bool {
        self.store.check()
    }

    pub fn vm_count(&self) -> usize {
        self.checker.vm_count()
    }
}

fn signed(s: &Session) -> Hello {
    Hello {
        session: s.id.clone(),
        extranonce: s.xn,
        until: s.until,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Option<Id> = Some([1u8; 32]);

    fn seen(height: u64, vault: u64, reward: u64) -> Option<SeenTip> {
        Some(SeenTip { id: [1u8; 32], height, vault, reward })
    }

    // reward 1_000_000: dev 10_000, rest 990_000, pool 297_000, miners 198_000, vault gain 495_000

    #[test]
    fn a_reorg_to_another_branch_gives_no_note() {
        // the new tip's parent is not the tip seen before: not paired with its vault
        assert_eq!(vault_note(true, seen(119, 2_000_000, 1_000_000), 120, Some([2u8; 32]), 2_495_000, 120, 5), None);
        assert_eq!(vault_note(true, seen(119, 2_000_000, 1_000_000), 120, None, 2_495_000, 120, 5), None);
    }

    #[test]
    fn a_payout_day_with_a_set_aside_notes_what_left_the_vault() {
        let n = vault_note(true, seen(119, 2_000_000, 1_000_000), 120, P, 2_495_000 - 700_000, 120, 77).unwrap();
        let want = VaultNote {
            height: 120,
            time: 77,
            set_aside: 700_000,
        };
        assert_eq!(n, want);
    }

    #[test]
    fn a_payout_day_where_the_vault_only_grew_notes_zero() {
        let n = vault_note(true, seen(239, 2_000_000, 1_000_000), 240, P, 2_495_000, 120, 5).unwrap();
        assert_eq!(n.set_aside, 0);
        let n = vault_note(true, seen(239, 2_000_000, 1_000_000), 240, P, 2_600_000, 120, 5).unwrap();
        assert_eq!(n.set_aside, 0, "more than expected is no set-aside");
    }

    #[test]
    fn a_day_that_is_no_payout_day_notes_nothing() {
        assert_eq!(vault_note(true, seen(120, 5, 1_000_000), 121, P, 400, 120, 1), None);
        assert_eq!(vault_note(true, seen(118, 5, 1_000_000), 119, P, 400, 120, 1), None);
    }

    #[test]
    fn a_skipped_block_a_reorg_a_first_look_or_no_day_notes_nothing() {
        assert_eq!(vault_note(true, seen(118, 5, 1_000_000), 120, P, 4, 120, 1), None, "gap");
        assert_eq!(vault_note(true, seen(120, 5, 1_000_000), 120, P, 4, 120, 1), None, "same height");
        assert_eq!(vault_note(true, seen(125, 5, 1_000_000), 120, P, 4, 120, 1), None, "back");
        assert_eq!(vault_note(true, None, 120, P, 4, 120, 1), None, "nothing seen before");
        assert_eq!(vault_note(true, seen(119, 5, 1_000_000), 120, P, 4, 0, 1), None, "day_blocks 0");
        assert_eq!(
            vault_note(true, seen(u64::MAX, 5, 1_000_000), 0, P, 4, 120, 1),
            None,
            "no overflow"
        );
    }

    #[test]
    fn without_the_dev_share_the_vault_gains_half_of_the_whole_reward() {
        // no dev share (goosecoin-main): the vault's part is 50% of the whole reward (500,000 of 1,000,000), not
        // half of what is left after the dev's 1% (495,000), so the same vault shows 5,000 more set aside
        let with = vault_note(true, seen(119, 2_000_000, 1_000_000), 120, P, 2_000_000, 120, 5).unwrap();
        let without = vault_note(false, seen(119, 2_000_000, 1_000_000), 120, P, 2_000_000, 120, 5).unwrap();
        assert_eq!((with.set_aside, without.set_aside), (495_000, 500_000));
        // a day where the vault only grew by its gain notes zero either way
        assert_eq!(vault_note(false, seen(239, 2_000_000, 1_000_000), 240, P, 2_500_000, 120, 5).unwrap().set_aside, 0);
        assert_eq!(vault_note(false, seen(239, 2_000_000, 1_000_000), 240, P, 2_495_000, 120, 5).unwrap().set_aside, 5_000);
    }
}
