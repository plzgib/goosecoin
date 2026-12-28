//! The node: puts the core, its thread, the server and the sync together, and is the context the
//! calls (p2p, api, local) are written against (net/app.py).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha3::{Digest, Sha3_256};

use goose_rules::codec::{TX_ORACLE_SET, TX_SEND};
use goose_rules::params::Params;

use crate::core::{Alarm, Core, HeaderOffer, Part, Tip, POW_SLICE};
use crate::waiting::snapshot_id;
use crate::{Event, Fault, Id, Peer, Res};

use super::guard::{log, Guard};
use super::jobs::{Class, CoreHooks, JobErr, Jobs};
use super::limits::NetLimits;
use super::peers::Peers;
use super::routes;
use super::server::Server;
use super::sync::Sync;
use super::wire::{Refused, W};

/// How many blocks a peer's stated chain may be ahead of ours before the node calls itself behind (a block
/// just found elsewhere reaches us within a poll; that is not catching up).
pub const BEHIND_BLOCKS: u64 = 3;

/// With no answer at all since the start, `no_peers` is raised after this long (or the silence limit if shorter).
pub const FIRST_CONTACT_SECONDS: f64 = 30.0;

pub const AGENT: &str = "goosenode-rs/0.1";

/// What the core thread publishes for answers that must not wait for it. Never changed after it is
/// made; replaced as a whole.
#[derive(Default)]
pub struct View {
    pub core_ready: bool,
    pub alarms: Vec<Alarm>,
    pub waiting: usize,
    pub ids: Vec<Id>,
    pub listing: Vec<Value>,
    pub snapshot: Option<Id>,
    pub snapshot_raw: Option<Vec<u8>>,
}

/// The clock is read here and nowhere else (net/clock.py). `now()` is whole seconds for the core,
/// `mono()` a monotonic number of seconds for deadlines and rates.
pub struct Clock {
    pub offset: i64,
    t0: Instant,
}

impl Clock {
    pub fn new(offset: i64) -> Clock {
        Clock { offset, t0: Instant::now() }
    }

    pub fn now(&self) -> u64 {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        (t + self.offset).max(0) as u64
    }

    pub fn mono(&self) -> f64 {
        self.t0.elapsed().as_secs_f64()
    }
}

/// How the node was started (the command line, `__main__.py`).
pub struct Options {
    pub host: String,
    pub port: u16,
    pub public: bool,
    pub peers: Vec<String>,
    pub proxies: Vec<super::server::ProxyNet>,
    pub allow_private: bool,
    pub origins: Vec<String>,
    pub alone: bool,
    pub discovery: bool,
    pub start_sync: bool,
    pub clock_offset: i64,
}

/// What this node knows of a transaction id (`GET /api/tx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxStatus {
    /// In this block of the node's best chain; `confirmations` counts that block.
    Mined { height: u64, block: Id, confirmations: u64 },
    /// On the node's waiting list: not in a block yet.
    Waiting,
    /// In no block of the best chain and not waiting here. It may have been dropped, or never sent
    /// here; the node cannot say more.
    Unknown,
}

pub struct Node {
    pub params: Arc<Params>,
    pub lim: NetLimits,
    pub clock: Clock,
    pub agent: String,
    pub public: bool,
    pub alone: bool,
    pub discovery: bool,
    /// this node's own public address, which it asks its peers to list (`--advertise`, issue 96)
    pub advertise: std::sync::OnceLock<String>,
    /// what each asked peer last answered when asked to list this node ("listed", "waiting", ...), for the
    /// operator (issue 108): the local status shows it
    pub listed_by: Mutex<std::collections::HashMap<String, String>>,
    pub allow_private: bool,
    pub origins: Vec<String>,
    pub versions: [u8; 32],
    pub local_token: String,
    tip: RwLock<Arc<Tip>>,
    view: RwLock<Arc<View>>,
    stop_reason: Mutex<Option<String>>,
    stop_cv: Condvar,
    pub fault: Mutex<Option<String>>,
    pub guard: Guard,
    heard: Mutex<Option<f64>>,
    pub jobs: Jobs,
    pub peers: Peers,
    pub sync: Option<Sync>,
    pub server: Server,
    core: Mutex<Option<Core>>,
    core_thread: Mutex<Option<JoinHandle<()>>>,
    stopped: AtomicBool,
    /// what the node mines and the goose pool it serves (net/mining.rs)
    pub mining: Mutex<super::mining::MiningState>,
    pub mining_io: Mutex<Option<JoinHandle<()>>>,
    pub mining_io_stop: AtomicBool,
    /// Mining alone is on (kept in line by `configure` and each tick): the core thread's quick step runs
    /// (net/jobs.rs `quick`), so a block the threads found is handed in, and new work given, at once.
    pub solo_on: AtomicBool,
    /// set once by `serve_pool`: the /pool/ calls answer
    pub pool_mode: AtomicBool,
    /// the pool's report desk (`POST /pool/report`): closed until `serve_pool` or `set_desk` opens it
    desk: RwLock<Arc<super::desk::Desk>>,
    /// The last answer of `GET /api/stats` and its time (kept for a few seconds).
    pub stats_cache: Mutex<Option<(u64, Value)>>,
    /// Held while one `GET /api/stats` scan runs, so that a flood starts one scan, not many.
    pub stats_busy: Mutex<()>,
    /// Held while one `GET /pool/stats` is answered: those who ask meanwhile wait, and find its answer kept.
    pub pool_stats_busy: Mutex<()>,
    /// Kessler@Home team 79's standing, for `GET /pool/team` (off until `team.watch`).
    pub team: crate::mine::team::TeamStats,
    /// The team's per-worker science speed, for `GET /pool/science` (off until `science.watch`).
    pub science: crate::mine::science::ScienceStats,
    /// `--explorer`: the index of the chain and its answers (net/explorer.rs)
    pub explorer: std::sync::OnceLock<Arc<dyn Explore>>,
}

/// The node knows the explorer by this alone: a program that never sets one (the wallets) does not carry its code.
pub trait Explore: Send + std::marker::Sync + std::panic::RefUnwindSafe {
    fn start(self: Arc<Self>, node: &Arc<Node>);
    fn join(&self);
    fn answer(&self, n: &Node, path: &str, q: &BTreeMap<String, String>) -> W<Value>;
}

impl Node {
    pub fn desk(&self) -> Arc<super::desk::Desk> {
        self.desk.read().unwrap().clone()
    }

    pub fn set_desk(&self, d: super::desk::Desk) {
        *self.desk.write().unwrap() = Arc::new(d);
    }
}

/// INTERFACE §2: SHA3-256("goosecoin|versions|" || u32(count) || count x (u64 height || u16 version)).
pub fn versions_hash(p: &Params) -> [u8; 32] {
    let mut d = b"goosecoin|versions|".to_vec();
    d.extend_from_slice(&(p.version_schedule.len() as u32).to_le_bytes());
    for (h, v) in &p.version_schedule {
        d.extend_from_slice(&h.to_le_bytes());
        d.extend_from_slice(&(*v as u16).to_le_bytes());
    }
    Sha3_256::digest(&d).into()
}

pub fn type_name(t: u8) -> &'static str {
    match t {
        TX_SEND => "send",
        TX_ORACLE_SET => "oracle_set",
        _ => "other",
    }
}

/// (export_time, base_height) from the fixed head of a snapshot (08 §3.2).
pub fn snapshot_facts(raw: &[u8]) -> Option<(u64, u64)> {
    if raw.len() < 19 {
        return None;
    }
    let a = u64::from_le_bytes(raw[3..11].try_into().unwrap());
    let b = u64::from_le_bytes(raw[11..19].try_into().unwrap());
    Some((a, b))
}

pub const TOKEN_FILE: &str = "local-token";

/// 32 random bytes as hex, in `<data>/local-token`, readable by its owner only (07 §8). An existing
/// file is kept if it holds a token.
pub fn load_or_create_token(dir: &Path) -> std::io::Result<String> {
    let path = dir.join(TOKEN_FILE);
    if let Ok(b) = std::fs::read(&path) {
        let t = b.trim_ascii();
        if t.len() == 64 && t.iter().all(|c| b"0123456789abcdef".contains(c)) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(m) = std::fs::metadata(&path) {
                    if m.permissions().mode() & 0o077 != 0 {
                        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                    }
                }
            }
            return Ok(String::from_utf8(t.to_vec()).unwrap());
        }
    }
    let mut raw = [0u8; 32];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut raw)
        .map_err(|_| std::io::Error::other("no random numbers from the system"))?;
    let tok = crate::hex(&raw);
    let tmp = dir.join(format!("{TOKEN_FILE}.new"));
    {
        use std::io::Write;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(format!("{tok}\n").as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)?;
    Ok(tok)
}

/// Compares two secrets in a time that does not depend on where they differ.
pub fn same_secret(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

struct Hooks(Weak<Node>);

impl CoreHooks for Hooks {
    fn on_tick(&self, core: &mut Core) -> Result<(), Fault> {
        let Some(n) = self.0.upgrade() else { return Ok(()) };
        let ev = core.tick(n.clock.now())?;
        n.log_events(&ev, Some(core));
        n.mining_tick(core)
    }

    fn on_refresh(&self, core: &mut Core) {
        if let Some(n) = self.0.upgrade() {
            n.refresh(core);
        }
    }

    fn after_job(&self, core: &mut Core) {
        if let Some(n) = self.0.upgrade() {
            let t = core.tip.clone();
            let mut g = n.tip.write().unwrap();
            if !Arc::ptr_eq(&g, &t) {
                *g = t;
            }
        }
    }

    fn quick(&self) -> bool {
        self.0.upgrade().is_some_and(|n| n.solo_on.load(Ordering::Acquire))
    }

    fn on_quick(&self, core: &mut Core) -> Result<(), Fault> {
        let Some(n) = self.0.upgrade() else { return Ok(()) };
        n.mining_quick(core)
    }

    fn on_fault(&self, f: &Fault) {
        if let Some(n) = self.0.upgrade() {
            n.on_fault(f);
        }
    }
}

impl Node {
    pub fn new(mut core: Core, lim: NetLimits, opts: Options, data_dir: Option<&Path>) -> std::io::Result<Arc<Node>> {
        let params = core.params.clone();
        let local_token = match data_dir {
            Some(d) => load_or_create_token(d)?,
            None => "0".repeat(64),
        };
        let server = Server::bind(&opts.host, opts.port, routes::all(&lim), opts.proxies.clone(), &lim)?;
        let peers = Peers::new(lim.clone(), opts.allow_private, opts.clock_offset)
            .with_default_port(crate::net::peers::default_port(&params.net_id));
        for u in &opts.peers {
            peers.add_named(u).map_err(std::io::Error::other)?;
        }
        let node = Arc::new(Node {
            versions: versions_hash(&params),
            agent: AGENT.chars().take(lim.agent_max).collect(),
            clock: Clock::new(opts.clock_offset),
            public: opts.public,
            alone: opts.alone,
            discovery: opts.discovery,
            advertise: std::sync::OnceLock::new(),
            listed_by: Mutex::new(std::collections::HashMap::new()),
            allow_private: opts.allow_private,
            origins: opts.origins.iter().map(|o| o.to_ascii_lowercase()).collect(),
            local_token,
            tip: RwLock::new(core.tip.clone()),
            view: RwLock::new(Arc::new(View::default())),
            stop_reason: Mutex::new(None),
            stop_cv: Condvar::new(),
            fault: Mutex::new(None),
            guard: Guard::new(lim.clone()),
            heard: Mutex::new(None),
            jobs: Jobs::new(lim.clone()),
            peers,
            sync: if opts.start_sync { Some(Sync::new(&lim)) } else { None },
            server,
            core: Mutex::new(None),
            core_thread: Mutex::new(None),
            stopped: AtomicBool::new(false),
            mining: Mutex::new(super::mining::MiningState { threads: 1, ..Default::default() }),
            mining_io: Mutex::new(None),
            mining_io_stop: AtomicBool::new(false),
            solo_on: AtomicBool::new(false),
            pool_mode: AtomicBool::new(false),
            desk: RwLock::new(Arc::new(super::desk::Desk::closed())),
            stats_cache: Mutex::new(None),
            stats_busy: Mutex::new(()),
            pool_stats_busy: Mutex::new(()),
            team: Default::default(),
            science: Default::default(),
            explorer: Default::default(),
            params,
            lim,
        });
        node.refresh(&mut core);
        *node.core.lock().unwrap() = Some(core);
        Ok(node)
    }

    /// Addresses kept from an earlier run: candidates, tried after the named ones.
    pub fn add_saved_peers(&self, urls: &[String]) {
        for u in urls {
            self.peers.add_saved(u);
        }
    }

    pub fn port(&self) -> u16 {
        self.server.port
    }

    // ------------------------------------------------------------ life
    pub fn start(self: &Arc<Self>) {
        let core = self.core.lock().unwrap().take().expect("started twice");
        let hooks: Arc<dyn CoreHooks> = Arc::new(Hooks(Arc::downgrade(self)));
        let me = self.clone();
        let h = std::thread::Builder::new()
            .name("core".into())
            .spawn(move || me.jobs.run(core, hooks))
            .expect("the core thread");
        *self.core_thread.lock().unwrap() = Some(h);
        Server::start(self);
        if let Some(s) = &self.sync {
            s.start(self);
        }
        if let Some(e) = self.explorer.get() {
            e.clone().start(self);
        }
        log::info(&format!(
            "node started: {} on {}:{}{}",
            self.params.net_id,
            self.server.host,
            self.port(),
            if self.public { " (public)" } else { "" }
        ));
    }

    /// No new connections; running jobs finish; the store is closed (the core is dropped with its thread).
    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        log::info("node stopping");
        if let Some(s) = &self.sync {
            s.stop();
        }
        self.server.stop();
        if let Some(e) = self.explorer.get() {
            e.join(); // before the core, which is to be the last to close the store
        }
        self.jobs.stop();
        if let Some(h) = self.core_thread.lock().unwrap().take() {
            let _ = h.join();
        }
        self.core.lock().unwrap().take();
        self.close_mining();
        log::info("node stopped");
    }

    pub fn request_stop(&self, reason: &str) {
        let mut g = self.stop_reason.lock().unwrap();
        if g.is_none() {
            *g = Some(reason.to_string());
        }
        self.stop_cv.notify_all();
    }

    /// True once a stop is asked for or under way.
    pub fn stopping(&self) -> bool {
        self.stopped.load(Ordering::SeqCst) || self.stop_reason.lock().unwrap().is_some()
    }

    /// Waits until a stop is asked for, at most `d`; returns the reason once there is one.
    pub fn wait_stop(&self, d: Duration) -> Option<String> {
        let g = self.stop_reason.lock().unwrap();
        let (g, _) = self.stop_cv.wait_timeout_while(g, d, |r| r.is_none()).unwrap();
        g.clone()
    }

    /// A fault of the core (a full disk, a damaged store) stops the node cleanly.
    pub fn on_fault(&self, f: &Fault) {
        log::error(&format!("the node cannot go on: {}", log::esc(&f.0, 300)));
        let mut g = self.fault.lock().unwrap();
        if g.is_none() {
            *g = Some(f.0.clone());
        }
        drop(g);
        self.request_stop("fault of the store");
    }

    // ------------------------------------------------------------ what the calls read
    pub fn tip(&self) -> Arc<Tip> {
        self.tip.read().unwrap().clone()
    }

    pub fn view(&self) -> Arc<View> {
        self.view.read().unwrap().clone()
    }

    /// Runs `f(core)` on the core thread; busy and slow become the answers of INTERFACE §7, a fault
    /// stops the node and is a 500.
    pub fn run<T: Send + 'static>(
        &self,
        cls: Class,
        f: impl FnOnce(&mut Core) -> Result<T, Fault> + Send + 'static,
    ) -> Result<T, Refused> {
        self.job(cls, self.lim.handler_seconds - 5.0, f).map_err(|e| match e {
            JobErr::Busy => Refused::new("busy", "the node is busy, try again", 503),
            JobErr::Timeout => Refused::new("busy", "the node took too long, try again", 503),
            JobErr::Fault(_) => Refused::new("fault", "the node cannot go on", 500),
        })
    }

    /// An offer of headers, checked in jobs of at most `POW_SLICE` proofs of work each, so that what else
    /// waits for the core thread (wallet calls, blocks, the pool) gets its turn between them. Each job
    /// has `job_timeout`, or the time left until `end` (a `clock.mono()` time) if that is less;
    /// `give_up` is asked between the jobs and, once it says yes, no further job is queued (what was
    /// checked stays checked). Once the headers are all checked, their answer is given even when a
    /// later job (releases only) is refused or does not run in time.
    pub fn offer_headers(
        &self,
        peer: &Peer,
        hbs: Vec<Vec<u8>>,
        now: u64,
        job_timeout: f64,
        end: Option<f64>,
        give_up: &dyn Fn() -> bool,
    ) -> Result<Res, JobErr> {
        let hbs = Arc::new(hbs);
        let mut st = HeaderOffer::default();
        // the answer once the headers are all checked and only releases are left
        let mut checked = None;
        loop {
            let (p2, h2) = (peer.clone(), hbs.clone());
            let t = match end {
                Some(e) => (e - self.clock.mono()).max(0.1).min(job_timeout),
                None => job_timeout,
            };
            let part = match self.job(Class::Blocks, t, move |c| {
                c.offer_headers_part(&p2, &h2, now, st, POW_SLICE)
            }) {
                Ok(part) => part,
                // a job of releases only that did not run in time: the headers' answer (with its
                // penalty) stands, and what is left of the release goes on in the next drain
                Err(e @ (JobErr::Busy | JobErr::Timeout)) => return checked.ok_or(e),
                Err(e) => return Err(e),
            };
            match part {
                Part::Done(r) => return Ok(r),
                Part::More(mut s) => {
                    if give_up() {
                        // the headers were all checked and only the release of what waited for them is
                        // left: the answer (with its penalty) is still given
                        return match s.answer_if_checked() {
                            Some(r) => Ok(r),
                            None => Err(JobErr::Timeout),
                        };
                    }
                    checked = s.checked();
                    st = s;
                }
            }
        }
    }

    /// `offer_headers` for a call from outside: the whole offer has the time of one handler.
    pub fn run_offer_headers(&self, peer: &Peer, hbs: Vec<Vec<u8>>, now: u64) -> Result<Res, Refused> {
        let t = self.lim.handler_seconds - 5.0;
        let end = self.clock.mono() + t;
        self.offer_headers(peer, hbs, now, t, Some(end), &|| self.clock.mono() >= end)
            .map_err(|e| match e {
                JobErr::Busy => Refused::new("busy", "the node is busy, try again", 503),
                JobErr::Timeout => Refused::new("busy", "the node took too long, try again", 503),
                JobErr::Fault(_) => Refused::new("fault", "the node cannot go on", 500),
            })
    }

    /// `f(core)` on the core thread; before the node starts, here (nothing else runs yet).
    pub fn with_core<T: Send + 'static>(
        &self,
        timeout: f64,
        f: impl FnOnce(&mut Core) -> Result<T, Fault> + Send + 'static,
    ) -> Result<T, JobErr> {
        {
            let mut g = self.core.lock().unwrap();
            if let Some(c) = g.as_mut() {
                return f(c).map_err(JobErr::Fault);
            }
        }
        self.job(Class::Control, timeout, f)
    }

    /// A job with its own timeout; a fault is also handed to `on_fault`.
    pub fn job<T: Send + 'static>(
        &self,
        cls: Class,
        timeout: f64,
        f: impl FnOnce(&mut Core) -> Result<T, Fault> + Send + 'static,
    ) -> Result<T, JobErr> {
        let r = self.jobs.call(cls, timeout, f);
        if let Err(JobErr::Fault(f)) = &r {
            self.on_fault(f);
        }
        r
    }

    pub fn ready_now(&self, v: &View) -> bool {
        v.core_ready && self.heard_recently()
    }

    /// A peer of our chain has ANSWERED a request of ours (a request from outside does not count:
    /// anyone can send one).
    pub fn heard(&self) {
        *self.heard.lock().unwrap() = Some(self.clock.mono());
    }

    pub fn heard_recently(&self) -> bool {
        if self.alone {
            return true;
        }
        let h = *self.heard.lock().unwrap();
        h.is_some_and(|h| self.clock.mono() - h <= self.lim.silence_seconds)
    }

    /// 07 §2 "catching up", as a node that was not given a minimum work or checkpoints sees it: an asked
    /// peer that answered lately states a chain with more work than ours and at least BEHIND_BLOCKS
    /// blocks more height. A peer that stated more work and gave no headers for it does not count, and
    /// what peers state counts for `claim_seconds` in all until one of them backs it (`Sync::claims_spent`):
    /// words alone must not stop block building. Not for --alone.
    pub fn behind_peers(&self) -> bool {
        self.stated_ahead() && !self.sync.as_ref().is_some_and(|s| s.claims_spent())
    }

    /// A peer whose word counts states a chain well ahead of ours, backed or not.
    pub(super) fn stated_ahead(&self) -> bool {
        if self.alone {
            return false;
        }
        let tip = self.tip();
        self.peers.any_claims(self.lim.silence_seconds, &tip.work, tip.height.saturating_add(BEHIND_BLOCKS))
    }

    /// A peer has answered lately AND the node holds (nearly) the best chain its peers state: the
    /// word "synced" and the gate for building blocks. `ready_now` (INTERFACE §2) stays as it was.
    pub fn in_step(&self) -> bool {
        self.heard_recently() && !self.behind_peers()
    }

    /// No answer from a peer for SILENCE_SECONDS (also since the start). Not for --alone.
    pub fn silent(&self) -> bool {
        if self.alone {
            return false;
        }
        let (r, limit) = match *self.heard.lock().unwrap() {
            Some(r) => (r, self.lim.silence_seconds),
            // nobody has answered since the start: say so sooner than after a lost link
            None => (0.0, self.lim.silence_seconds.min(FIRST_CONTACT_SECONDS)),
        };
        self.clock.mono() - r > limit
    }

    pub fn alarm_words(&self, v: &View) -> Vec<String> {
        let mut words: Vec<String> = v.alarms.iter().map(|a| a.kind.clone()).collect();
        if self.silent() {
            words.push("no_peers".into());
        }
        if let Some(s) = &self.sync {
            words.extend(s.alarm_words(&self.peers.active_urls()));
        }
        let mut out: Vec<String> = Vec::new();
        for w in words {
            if !out.contains(&w) {
                out.push(w);
            }
        }
        out
    }

    /// The name the core knows a sender by: the URL of an asked peer at that address, else the address.
    pub fn peer_id(&self, addr: &str) -> Peer {
        Some(self.peers.by_ip(addr).unwrap_or_else(|| format!("in:{addr}")))
    }

    pub fn local_extra(&self, d: &mut serde_json::Map<String, Value>) {
        let v = self.view();
        let va = v.alarms.iter().find(|a| a.kind == "version");
        self.mining_status(d);
        let (peers_list, peers_counts) = self.peers.snapshot_with_counts();
        d.insert("peers".into(), Value::Array(peers_list));
        d.insert("net".into(), self.server.net_stats(self.lim.conn_max, peers_counts));
        if let Some(me) = self.advertise.get() {
            d.insert("advertise".into(), self.listing_status(me));
        }
        d.insert("log".into(), json!(log::lines()));
        d.insert(
            "version_alarm".into(),
            match va {
                None => Value::Null,
                Some(a) => json!(if a.blocking == Some(true) { "blocking" } else { "listed" }),
            },
        );
    }

    /// Whether the asked peers list this node (`--advertise`, issue 108): its address, how many asked peers were
    /// asked and how many list it, and each one's last answer. Only peers still asked count.
    pub fn listing_status(&self, me: &str) -> Value {
        let active = self.peers.active_urls();
        let heard = self.listed_by.lock().unwrap();
        let mut each: Vec<(&String, &String)> = heard.iter().filter(|(u, _)| active.contains(u)).collect();
        each.sort();
        let listed = each.iter().filter(|(_, s)| s.as_str() == "listed").count();
        json!({
            "address": me,
            "asked": each.len(),
            "listed": listed,
            "peers": each.iter().map(|(u, s)| json!({"address": u, "status": s})).collect::<Vec<_>>(),
        })
    }

    pub fn waiting_tx(&self, txid: Id) -> Result<Option<Vec<u8>>, Refused> {
        self.run(Class::Reads, move |c| Ok(c.waiting_tx(&txid)))
    }

    /// Where a transaction is: in a block of the best chain, on the waiting list, or unknown to this
    /// node. One indexed read: the work does not grow with the chain. A wallet in the same process
    /// asks this directly; `GET /api/tx` answers the same for the others.
    pub fn tx_status(&self, txid: Id) -> Result<TxStatus, Refused> {
        self.run(Class::Reads, move |c| {
            if let Some((height, block)) = c.tx_on_best(&txid)? {
                let confirmations = (c.tip.height + 1).saturating_sub(height);
                return Ok(TxStatus::Mined {
                    height,
                    block,
                    confirmations,
                });
            }
            Ok(if c.waiting_tx(&txid).is_some() {
                TxStatus::Waiting
            } else {
                TxStatus::Unknown
            })
        })
    }

    pub fn waiting_detail(&self, n: usize) -> (Vec<Value>, Value) {
        let v = self.view();
        let mut snap = Value::Null;
        if let (Some(raw), Some(id)) = (&v.snapshot_raw, &v.snapshot) {
            if let Some((t, h)) = snapshot_facts(raw) {
                snap = json!({"id": crate::hex(id), "export_time": t.to_string(), "base_height": h.to_string()});
            }
        }
        (v.listing.iter().take(n).cloned().collect(), snap)
    }

    // ------------------------------------------------------------ results of core calls
    /// Penalty points to the address, events to the log, news to the peers.
    pub fn after(&self, addr: &str, res: &Res, kind: &'static str, payload: &[u8]) {
        if res.penalty > 0 {
            self.guard.add_points(addr, res.penalty);
        }
        self.log_events(&res.events, None);
        if res.relay && matches!(kind, "block" | "tx" | "snapshot") {
            if let Some(s) = &self.sync {
                self.peers.post_news(kind, payload, Some(addr), None);
                s.wake();
            }
        }
    }

    /// A block that this node made and its core took: news for the peers.
    pub fn relay_block(&self, raw: &[u8]) {
        if let Some(s) = &self.sync {
            self.peers.post_news("block", raw, None, None);
            s.wake();
        }
    }

    /// Events of a core call to the log. `snapshot` (a snapshot kept aside as `early`, and so not
    /// relayed when it came, is now the waiting one, 07 §4) is news for the peers. `core` is given
    /// on the core thread only.
    pub fn log_events(&self, events: &[Event], core: Option<&mut Core>) {
        let mut snapshot = false;
        for e in events {
            let s = |k: &str| match e.get(k) {
                Some(Value::String(x)) => log::esc(x, 200),
                Some(v) => log::esc(&v.to_string(), 200),
                None => "None".into(),
            };
            match e.kind.as_str() {
                "tip" => log::info(&format!("new tip at height {}", s("height"))),
                "reorg" => log::warn(&format!("reorganisation of {} blocks", s("depth"))),
                "alarm" => log::warn(&format!("alarm {}: {}", s("alarm"), s("text"))),
                "alarm_cleared" => log::warn(&format!("alarm {} is over: {}", s("alarm"), s("text"))),
                "snapshot" => {
                    log::info("a snapshot kept aside now waits");
                    snapshot = true;
                }
                k => log::info(&format!("event {}", log::esc(k, 100))),
            }
        }
        if snapshot {
            self.post_waiting_snapshot(core);
        }
    }

    fn post_waiting_snapshot(&self, core: Option<&mut Core>) {
        let Some(s) = &self.sync else { return };
        let raw = match core {
            Some(c) => c.waiting_snapshot(),
            None => match self.job(Class::Reads, self.lim.handler_seconds - 5.0, |c| Ok(c.waiting_snapshot())) {
                Ok(r) => r,
                Err(_) => return, // the peers still see it in `waiting` and ask for it
            },
        };
        if let Some(raw) = raw {
            self.peers.post_news("snapshot", &raw, None, None);
            s.wake();
        }
    }

    /// Called on the core thread (and once before it starts). Builds the View.
    fn refresh(&self, core: &mut Core) {
        let ids = core.waiting_ids(self.lim.waiting_max);
        let rows: Vec<Value> = core
            .waiting_info(self.lim.api_waiting_max)
            .into_iter()
            .map(|(t, ty, size, _fee, seen)| {
                json!({"id": crate::hex(&t), "type": type_name(ty), "bytes": size, "seen": seen.to_string()})
            })
            .collect();
        let snap = core.waiting_snapshot();
        let v = View {
            core_ready: core.ready(),
            alarms: core.alarms(),
            waiting: ids.len(),
            ids,
            listing: rows,
            snapshot: snap.as_deref().map(snapshot_id),
            snapshot_raw: snap,
        };
        *self.view.write().unwrap() = Arc::new(v);
        *self.tip.write().unwrap() = core.tip.clone();
    }
}
