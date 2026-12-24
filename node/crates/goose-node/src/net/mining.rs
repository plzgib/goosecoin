//! The mining part in the running node (net/mining.py): mining alone, pool mode (`/pool/`,
//! INTERFACE §4) and mining for a pool (`/local/pool`, §5), over the types of `crate::mine`.
//!
//! Threads. Everything that reads or changes the core, the pool or the member runs on the core
//! thread: in the node's tick or as a job. Sockets are never touched there. The member's requests
//! to its pool are made by a thread of their own that takes the member's actions in one job, sends
//! them, and hands the answers back in another job. Nothing here signs: the sign-in of a member is
//! the one the wallet signed (§4, §5).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use goose_rules::crypto;
use goose_rules::hash::{address_of, is_reserved, Addr};

use crate::core::Core;
use crate::mine::member::{Action, Reply, Signin, WorkReply};
use crate::mine::pool::{PendingShare, Refusal, PR};
use crate::mine::rx::Checker;
use crate::mine::{Miner, Pool, PoolLimits, PoolMember, SoloMining};
use crate::Fault;

use super::client::fetch;
use super::guard::log;
use super::jobs::{Class, JobErr};
use super::node::Node;
use super::server::Request;
use super::wire::{self, bad, Refused, W};

/// The largest answer of a pool that a member reads.
pub const ANSWER_BYTES: usize = 16_384;
const IO_IDLE: Duration = Duration::from_millis(250);
const IO_BUSY: Duration = Duration::from_millis(100);

/// The HTTP status each word of the pool travels with (INTERFACE §1, §7).
pub fn error_status(word: &str) -> u16 {
    match word {
        "bad_request" | "old_job" | "duplicate" | "low_share" => 400,
        "not_allowed" => 403,
        "no_session" => 404,
        "too_many" => 429,
        _ => 503,
    }
}

fn refused(r: Refusal) -> Refused {
    Refused::new(r.word, r.detail, error_status(r.word))
}

/// What the node mines and for whom. Lives in the node; changed on the core thread only.
#[derive(Default)]
pub struct MiningState {
    pub miner: Option<Arc<Miner>>, // made when first needed; no thread mines before that
    pub on: bool,
    pub threads: usize,
    pub address: Option<Addr>, // where mining alone pays
    pub solo: Option<SoloMining>,
    pub pool_url: Option<String>, // mining for this pool (a member)
    pub hello: Option<Signin>,
    pub member: Option<PoolMember>,
    pub member_gen: u64,
    pub pool: Option<Pool>, // pool mode
}

// ---------------------------------------------------------------- reading the sign-in
pub fn session_text(v: &Value, k: &str, maxlen: usize) -> W<String> {
    match v.as_str() {
        Some(s) if !s.is_empty() && s.len() <= maxlen && s.bytes().all(|c| b"0123456789abcdef.".contains(&c)) => {
            Ok(s.to_string())
        }
        _ => Err(bad(format!("{k}: the text the pool gave"))),
    }
}

/// The fields of `/pool/hello` (as the wallet signed them) from a JSON object.
pub fn read_hello(obj: &Map<String, Value>) -> W<Signin> {
    wire::exact_keys(obj, &["addr", "pk", "expiry", "sig"])?;
    Ok(Signin {
        addr: wire::id32(&obj["addr"], "hello.addr")?,
        pk: wire::hexbytes(&obj["pk"], "hello.pk", Some(crypto::PK_BYTES), None, 1)?,
        expiry: wire::decimal(&obj["expiry"], "hello.expiry", 20, Some(u64::MAX))?,
        sig: wire::hexbytes(&obj["sig"], "hello.sig", Some(crypto::SIG_BYTES), None, 1)?,
    })
}

pub fn hello_json(h: &Signin) -> Value {
    json!({"addr": crate::hex(&h.addr), "pk": crate::hex(&h.pk), "expiry": h.expiry.to_string(), "sig": crate::hex(&h.sig)})
}

/// INTERFACE §4: a node sends a sign-in only over TLS, or to a pool on its own machine.
pub fn signin_url_ok(url: &str) -> bool {
    let Some((scheme, host, _)) = wire::peer_address(url) else {
        return false;
    };
    scheme == "https" || host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback())
}

fn guarded<T>(f: impl FnOnce() -> PR<T>) -> PR<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => {
            log::error("a bug of the pool, caught at the border of a call");
            Ok(Err(Refusal {
                word: "busy",
                detail: "the pool failed".into(),
            }))
        }
    }
}

fn job_refused(e: JobErr) -> Refused {
    match e {
        JobErr::Busy => Refused::new("busy", "the node is busy, try again", 503),
        JobErr::Timeout => Refused::new("busy", "the node took too long, try again", 503),
        JobErr::Fault(_) => Refused::new("fault", "the node cannot go on", 500),
    }
}

impl Node {
    pub fn mining(&self) -> MutexGuard<'_, MiningState> {
        self.mining.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// INTERFACE §2 `ready` as the mining part reads it: the core is ready (not catching up, no
    /// version alarm: 07 §2, §5) AND the node is in step (`in_step`: a peer of this chain has
    /// answered within SILENCE_SECONDS and none states a chain well ahead of ours), or the node runs
    /// alone. Core thread.
    pub fn ready_to_build(&self, core: &Core) -> bool {
        self.in_step() && core.ready()
    }

    /// Core thread, after the core's tick: the pool's tick and mining alone.
    pub fn mining_tick(&self, core: &mut Core) -> Result<(), Fault> {
        let now = self.clock.now();
        let heard = self.heard_recently();
        let r = catch_unwind(AssertUnwindSafe(|| -> Result<(), Fault> {
            let mut g = self.mining();
            if let Some(pool) = g.pool.as_mut() {
                pool.behind = self.behind_peers();
                for e in pool.tick(core, now, heard)? {
                    match e["kind"].as_str() {
                        Some("block") => {
                            log::info(&format!("the goose pool found the block at height {}", e["height"]))
                        }
                        Some("block_fault") => log::error(&format!(
                            "the core refused a block of the goose pool: {} {}",
                            e["status"], e["code"]
                        )),
                        _ => {}
                    }
                }
            }
            self.solo_step(core, now, g)
        }));
        match r {
            Ok(x) => x,
            Err(_) => {
                log::error("the mining part failed in its tick");
                Ok(())
            }
        }
    }

    /// Mining alone, at a tick or a quick step: hands in what the threads found, gives them new work when the tip
    /// moved, and relays a block the core took. Keeps `solo_on` in line with the state.
    fn solo_step(&self, core: &mut Core, now: u64, mut g: MutexGuard<'_, MiningState>) -> Result<(), Fault> {
        let ready = self.in_step() && core.ready();
        let on = g.on;
        self.solo_on.store(on && g.solo.is_some(), Ordering::Release);
        let res = match g.solo.as_mut() {
            Some(solo) if on => solo.tick(core, now, ready)?,
            _ => Vec::new(),
        };
        drop(g);
        for r in res {
            self.log_events(&r.events, Some(core));
            if let (true, Some(id)) = (r.relay, r.id) {
                log::info("mined a block");
                if let Some(raw) = core.block(&id)? {
                    self.relay_block(&raw);
                }
            }
        }
        Ok(())
    }

    /// Core thread, between the ticks (net/jobs.rs `quick`, every 50 ms at most, only when no job waits, only while
    /// mining alone): a block the threads found is handed in, and work on a new tip given out, at once instead of at
    /// the next tick (up to a second later: a second of hashing on a dead block in every 30). Everything else stays
    /// on the tick. A pool member has its own loop (`member_io`, every 100 ms) and the goose pool builds new work
    /// when it is asked for it. (Idea from SidGrip, community PR #73.)
    pub fn mining_quick(&self, core: &mut Core) -> Result<(), Fault> {
        let now = self.clock.now();
        // as in the tick: a fault of the core stops the node, a panic of the mining part is only logged
        match catch_unwind(AssertUnwindSafe(|| self.solo_step(core, now, self.mining()))) {
            Ok(x) => x,
            Err(_) => {
                log::error("mining alone failed between ticks");
                Ok(())
            }
        }
    }

    fn get_miner(&self, st: &mut MiningState) -> Arc<Miner> {
        st.miner
            .get_or_insert_with(|| Arc::new(Miner::new(self.params.clone())))
            .clone()
    }

    /// Core thread: puts the miner, mining alone and the member in line with the settings.
    fn configure(&self, st: &mut MiningState) {
        let m = self.get_miner(st);
        let member = st.on && st.member.is_some();
        if member {
            if st.solo.is_some() {
                st.solo = None;
                m.clear_job();
                m.poll();
                let mb = st.member.as_mut().unwrap();
                mb.job = None;
                mb.want_work = true;
            }
        } else if let (true, Some(addr)) = (st.on, st.address) {
            if st.solo.as_ref().is_none_or(|s| s.address != addr) {
                m.clear_job();
                m.poll();
                if let Some(mb) = st.member.as_mut() {
                    mb.job = None;
                }
                st.solo = Some(SoloMining::new(m.clone(), addr));
            }
        } else {
            st.solo = None;
        }
        if !st.on {
            m.clear_job();
            m.poll();
            if let Some(mb) = st.member.as_mut() {
                mb.job = None;
                mb.want_work = true;
            }
        }
        m.set_threads(if st.on { st.threads } else { 0 });
        self.solo_on.store(st.on && st.solo.is_some(), Ordering::Release);
    }

    // ------------------------------------------------------------ the settings
    /// /local/mining: on or off, the threads, and the address mining alone pays (a member is paid
    /// at the address of its sign-in).
    pub fn set_mining(self: &Arc<Self>, on: bool, threads: usize, miner: Option<Addr>) -> W<()> {
        if miner.is_some_and(|a| is_reserved(&a)) {
            return Err(bad("miner: a plain address, not a reserved one"));
        }
        if on && threads == 0 {
            return Err(bad("threads: at least 1 to mine"));
        }
        let me = self.clone();
        self.with_core(30.0, move |_core| {
            let mut g = me.mining();
            g.on = on;
            if threads > 0 {
                g.threads = threads;
            }
            if let Some(a) = miner {
                g.address = Some(a);
            }
            if g.on && g.member.is_none() && g.address.is_none() {
                g.on = false;
                return Ok(Err(bad("miner: no address to mine to")));
            }
            me.configure(&mut g);
            Ok(Ok(()))
        })
        .map_err(job_refused)?
    }

    /// /local/pool: mine for the pool at `url` with the sign-in `hello`, or alone when `url` is None.
    pub fn set_pool(self: &Arc<Self>, url: Option<String>, hello: Option<Signin>) -> W<()> {
        if let Some(u) = &url {
            if wire::peer_address(u).is_none() {
                return Err(bad("url: an address like https://host:port"));
            }
            if !signin_url_ok(u) {
                return Err(Refused::new(
                    "not_allowed",
                    "a sign-in is sent only over https, or to a pool on this machine",
                    403,
                ));
            }
            let Some(h) = &hello else {
                return Err(bad("hello: the sign-in for this pool"));
            };
            if address_of(&h.pk) != h.addr {
                return Err(bad("hello: the key is not the key of this address"));
            }
            if is_reserved(&h.addr) {
                return Err(bad("hello: this address cannot be paid"));
            }
            if h.expiry <= self.clock.now() {
                return Err(bad("hello: the sign-in has run out"));
            }
        }
        let me = self.clone();
        let joined = url.is_some();
        self.with_core(30.0, move |_core| {
            let mut g = me.mining();
            g.pool_url = url.clone();
            g.hello = hello.clone();
            match (url, hello) {
                (Some(_), Some(h)) => {
                    let m = me.get_miner(&mut g);
                    m.clear_job();
                    m.poll();
                    let mut mb = PoolMember::new(me.params.clone(), m, false);
                    mb.set_signin(h);
                    g.member = Some(mb);
                    g.member_gen += 1;
                    g.solo = None;
                }
                _ => g.member = None,
            }
            me.configure(&mut g);
            Ok(())
        })
        .map_err(job_refused)?;
        if joined {
            self.start_member_io();
        }
        Ok(())
    }

    /// Pool mode: the goose pool over the node's core. Call before the node starts.
    pub fn serve_pool(&self, operator: Addr, data_dir: &Path, name: &str) -> Result<(), Fault> {
        let pool = Pool::open(
            self.params.clone(),
            operator,
            data_dir,
            name,
            PoolLimits::default(),
            None,
        )?;
        self.mining().pool = Some(pool);
        self.pool_mode.store(true, Ordering::SeqCst);
        self.set_desk(super::desk::Desk::from_env(self.lim.clone()));
        Ok(())
    }

    /// For /local/status: what mines, and how the member and the pool are doing.
    pub fn mining_status(&self, d: &mut Map<String, Value>) {
        let now = self.clock.now();
        let mut g = self.mining();
        let m = g.miner.clone();
        let mining = g.on && (g.solo.is_some() || g.member.is_some());
        d.insert("mining".into(), json!(mining));
        d.insert("threads".into(), json!(m.as_ref().map(|m| m.threads()).unwrap_or(0)));
        d.insert(
            "hashrate".into(),
            json!(m
                .as_ref()
                .map(|m| (m.hashrate() as u64).to_string())
                .unwrap_or("0".into())),
        );
        let miner = match (&g.member, &g.hello, g.address) {
            (Some(_), Some(h), _) => json!(crate::hex(&h.addr)),
            (_, _, Some(a)) => json!(crate::hex(&a)),
            _ => Value::Null,
        };
        d.insert("miner".into(), miner);
        d.insert("pool".into(), json!(g.pool_url));
        if let Some(mb) = &g.member {
            let s = mb.status(now);
            d.insert(
                "member".into(),
                json!({"mode": s.mode, "signed_in": s.signed_in, "working": s.working, "alarms": s.alarms,
                       "signin_expiring": s.signin_expiring, "quiet": s.quiet, "shares": s.shares, "accepted": s.accepted,
                       "blocks": s.blocks}),
            );
        }
        if let Some(s) = &g.solo {
            // mining alone on this node: how many blocks it has found since mining last started
            d.insert("solo".into(), json!({"blocks": s.found}));
        }
        if let Some(p) = g.pool.as_mut() {
            let s = p.status(now, false);
            let window: Vec<Value> = s
                .window
                .iter()
                .map(|(a, n)| json!({"addr": crate::hex(a), "shares": n}))
                .collect();
            d.insert(
                "pool_mode".into(),
                json!({"name": p.name, "members": s.members, "shares": s.shares,
                       "hashrate": (s.hashrate as u64).to_string(), "blocks_found": s.blocks_found,
                       "sessions": s.sessions, "faults": s.faults, "window": window}),
            );
        }
    }

    // ------------------------------------------------------------ the member's thread
    fn start_member_io(self: &Arc<Self>) {
        let mut h = self.mining_io.lock().unwrap();
        if h.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        self.mining_io_stop.store(false, Ordering::SeqCst);
        let weak = Arc::downgrade(self);
        *h = std::thread::Builder::new()
            .name("pool-member".into())
            .spawn(move || member_io(weak))
            .ok();
    }

    /// After the core thread stopped: the member's thread, the miner's threads and the pool's store.
    pub fn close_mining(&self) {
        self.mining_io_stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.mining_io.lock().unwrap().take() {
            let end = Instant::now() + Duration::from_secs(15);
            while !h.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            if h.is_finished() {
                let _ = h.join();
            }
        }
        let mut g = self.mining();
        if let Some(m) = g.miner.take() {
            m.stop();
        }
        g.solo = None;
        g.member = None;
        g.pool = None; // the pool's store is closed when it is dropped
        self.solo_on.store(false, Ordering::Release);
    }
}

fn member_io(weak: std::sync::Weak<Node>) {
    loop {
        let Some(node) = weak.upgrade() else { return };
        if node.mining_io_stop.load(Ordering::SeqCst) {
            return;
        }
        let n2 = node.clone();
        let took = node.job(Class::Control, 10.0, move |core| {
            let now = n2.clock.now();
            let ready = n2.ready_to_build(core);
            let mut g = n2.mining();
            let (on, url, gen) = (g.on, g.pool_url.clone(), g.member_gen);
            let Some(mb) = g.member.as_mut() else { return Ok(None) };
            if !on {
                return Ok(None);
            }
            Ok(Some((gen, url, mb.actions(core, now, ready)?)))
        });
        let got = match took {
            Ok(g) => g,
            Err(JobErr::Fault(_)) => return,
            Err(_) => {
                drop(node);
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
        };
        let (gen, url, actions) = match got {
            Some((g, Some(u), a)) if !a.is_empty() => (g, u, a),
            other => {
                drop(node);
                std::thread::sleep(if other.is_none() { IO_IDLE } else { IO_BUSY });
                continue;
            }
        };
        let replies: Vec<(Action, Option<Reply>)> = actions
            .into_iter()
            .map(|a| {
                let r = send(&node, &url, &a);
                (a, r)
            })
            .collect();
        let n2 = node.clone();
        let gave = node.job(Class::Control, 10.0, move |core| {
            let now = n2.clock.now();
            let mut g = n2.mining();
            if g.member_gen != gen {
                return Ok(());
            }
            if let Some(mb) = g.member.as_mut() {
                for (a, r) in replies {
                    mb.answer(core, &a, r, now)?;
                }
            }
            Ok(())
        });
        if let Err(JobErr::Fault(_)) = gave {
            return;
        }
    }
}

/// One action of the member as a request to its pool; the answer in the form the member reads,
/// `Unsent` when the request was not all written (the pool cannot have it), or None when there was
/// no answer to it.
fn send(node: &Node, url: &str, action: &Action) -> Option<Reply> {
    let (scheme, host, port) = wire::peer_address(url)?;
    let lim = &node.lim;
    let (kind, r) = match action {
        Action::Hello(h) => (
            "hello",
            fetch(
                &scheme,
                &host,
                port,
                "POST",
                "/pool/hello",
                Some(&hello_json(h)),
                ANSWER_BYTES,
                false,
                lim,
            ),
        ),
        Action::Work(s) => (
            "work",
            fetch(
                &scheme,
                &host,
                port,
                "GET",
                &format!("/pool/work?session={s}"),
                None,
                ANSWER_BYTES,
                false,
                lim,
            ),
        ),
        Action::Share(s, j, n) => (
            "share",
            fetch(
                &scheme,
                &host,
                port,
                "POST",
                "/pool/share",
                Some(&json!({"session": s, "job": j, "nonce": n.to_string()})),
                ANSWER_BYTES,
                false,
                lim,
            ),
        ),
    };
    let r = match r {
        Ok((_, r, _)) => r,
        Err(e) => {
            log::info(&format!(
                "the pool did not answer {kind}: {}",
                log::esc(&e.to_string(), 200)
            ));
            return if e.sent { None } else { Some(Reply::Unsent) };
        }
    };
    if r.get("ok") != Some(&Value::Bool(true)) {
        return match r.get("error") {
            Some(Value::String(w)) => Some(Reply::Refused(w.chars().take(64).collect())),
            _ => None,
        };
    }
    let warn = || {
        log::warn(&format!(
            "the pool's answer to {kind} is not in the form of INTERFACE §4"
        ))
    };
    match action {
        Action::Hello(_) => {
            let s = r.get("session").and_then(|v| session_text(v, "session", 64).ok());
            let u = r
                .get("until")
                .and_then(|v| wire::decimal(v, "until", 20, Some(u64::MAX)).ok());
            match (s, u) {
                (Some(session), Some(until)) => Some(Reply::Hello { session, until }),
                _ => {
                    warn();
                    None
                }
            }
        }
        Action::Work(_) => {
            let w = (|| -> Option<WorkReply> {
                Some(WorkReply {
                    job: Some(session_text(r.get("job")?, "job", 80).ok()?),
                    header: Some(wire::hexbytes(r.get("header")?, "header", Some(194), None, 1).ok()?),
                    target: Some(wire::id32(r.get("target")?, "target").ok()?),
                    share_target: Some(wire::id32(r.get("share_target")?, "share_target").ok()?),
                    height: Some(wire::decimal(r.get("height")?, "height", 20, Some(u64::MAX)).ok()?),
                })
            })();
            Some(Reply::Work(w.unwrap_or_else(|| {
                warn();
                WorkReply {
                    job: Some(String::new()),
                    ..Default::default()
                }
            })))
        }
        Action::Share(..) => Some(Reply::Share {
            block: r.get("block") == Some(&Value::Bool(true)),
        }),
    }
}

// ---------------------------------------------------------------- /local/mining and /local/pool
pub fn local_mining(n: &Arc<Node>, on: bool, threads: usize, miner: Addr) -> W<(u16, Value)> {
    n.set_mining(on, threads, Some(miner))?;
    Ok((200, local_state(n)))
}

pub fn local_pool(n: &Arc<Node>, url: Option<String>, hello: Option<&Map<String, Value>>) -> W<(u16, Value)> {
    let h = match hello {
        None => None,
        Some(o) => Some(read_hello(o)?),
    };
    n.set_pool(url, h)?;
    Ok((200, local_state(n)))
}

fn local_state(n: &Node) -> Value {
    let mut d = Map::new();
    n.mining_status(&mut d);
    d.insert("ok".into(), json!(true));
    Value::Object(d)
}

// ---------------------------------------------------------------- pool mode: /pool/ (INTERFACE §4)
/// The peer the pool counts sign-ins, sessions and bars against: an IPv4 address, or the /64 of an
/// IPv6 one (one machine commonly holds a whole /64; review of 2026-12-02).
pub fn peer_key(addr: &str) -> String {
    match addr.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(a)) if a.to_ipv4_mapped().is_none() => {
            let s = a.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
        Ok(std::net::IpAddr::V6(a)) => a.to_ipv4_mapped().unwrap().to_string(),
        _ => addr.to_string(),
    }
}

/// A node that is no pool answers the /pool/ calls as it answers an unknown path.
pub fn pool_gate(n: &Arc<Node>, _req: &Request) -> W<()> {
    if !n.pool_mode.load(Ordering::SeqCst) {
        return Err(Refused::new("not_found", "no such call", 404));
    }
    Ok(())
}

fn pool_call<T: Send + 'static>(
    n: &Arc<Node>,
    f: impl FnOnce(&mut Pool, &mut Core, u64, bool) -> PR<T> + Send + 'static,
) -> W<T> {
    let me = n.clone();
    let r = n.run(Class::Entries, move |core| {
        let now = me.clock.now();
        let heard = me.heard_recently();
        let mut g = me.mining();
        let Some(pool) = g.pool.as_mut() else {
            return Ok(Err(Refusal {
                word: "not_ready",
                detail: "this node is no pool".into(),
            }));
        };
        pool.behind = me.behind_peers();
        guarded(|| f(pool, core, now, heard))
    })?;
    r.map_err(refused)
}

/// `GET /pool/stats` (Rust node addition, read-only). The field names of `pool` follow MiningBoard's
/// listing JSON (`coin`, `pool.hashrate` in H/s, `pool.miners`). Days are UTC days: "day" is today so
/// far, "week" the last 7 days with today. Each miner's `hashrate` is an estimate from its shares of the last
/// minutes (the pool's own span), so the listed ones need not add up to `pool.hashrate`. Uptime is the share of that time in which shares came in.
pub fn pool_stats(n: &Arc<Node>) -> W<(u16, Value)> {
    let _one = n.pool_stats_busy.lock().unwrap_or_else(|e| e.into_inner());
    let now = n.clock.now();
    // under the lock only what is in memory; the scans of the file run on a connection of their own
    let (st, reader, name) = {
        let mut g = n.mining();
        let Some(pool) = g.pool.as_mut() else {
            return Err(Refused::new("not_found", "no such call", 404));
        };
        if let Some((t, v)) = &pool.stats_cache {
            if now >= *t && now - *t < crate::mine::pool::STATS_CACHE {
                return Ok((200, v.clone()));
            }
        }
        let (st, reader) = pool.stats_parts(now);
        (st, reader, pool.name.clone())
    };
    let s = reader
        .read(now, crate::mine::pool::STATS_MINERS)
        .map_err(|e| Refused::new("busy", format!("the pool cannot read its numbers now: {}", e.0), 503))?;
    let v = stats_json(now, &name, &st, &s);
    if let Some(pool) = n.mining().pool.as_mut() {
        pool.stats_cache = Some((n.clock.now(), v.clone())); // from now, so that a slow read is kept as long
    }
    Ok((200, v))
}

/// The answer of `GET /pool/stats` from the pool's numbers in memory and in its file.
///
/// History (Rust node addition, issue 130): `pool.reward` (the next block, base units) and `pool.miners_part` (the
/// miners' total in spec 4.1: (r - r/100)/5, or r/5 on a network without the dev share); `pool.dev_share` (true
/// when the network pays the dev share of 03 §4.1, false on goosecoin-main); `pool.hours` (UTC hours of the last day with shares, oldest first:
/// `t` the hour's start, `seconds` 3600 or the time so far for the current hour, `work` in hashes, `blocks`,
/// `expected` the blocks the shares were worth); `pool.luck_24h` (their sums); `pool.recent_blocks` (the newest 10,
/// `effort` the blocks worth of shares since the block before, so 1.0 is average luck); `pool.paid_today`
/// (blocks found today and the miners' part of them, base units). Each listed miner has `cut`: the fraction of
/// `miners_part` it would get if a block were found now. That is an ESTIMATE from the pay window's share counts
/// (the pool has no core here): it ignores which addresses are new to the chain, and the template in work may
/// differ. It is null for a miner outside the top MAX_SPLIT of the window. `pool.vault` (issue 147) is
/// `{height, time, set_aside}` of the last payout day the pool saw (what moved from the vault into held tranches,
/// 0 for none), or null before one.
pub fn stats_json(
    now: u64,
    name: &str,
    st: &crate::mine::pool::Status,
    s: &crate::mine::poolstore::StatsRead,
) -> Value {
    use crate::mine::poolstore::{DAY, HOUR};
    let today = now % DAY;
    let day_span = today.max(1) as f64;
    let week_span = (6 * DAY + today).max(1) as f64;
    let part = |a: u64, span: f64| ((a as f64 / span).min(1.0) * 10_000.0).round() / 10_000.0;
    let r4 = |x: f64| (x * 10_000.0).round() / 10_000.0;
    let three = |x: [u64; 3]| json!({"day": x[0], "week": x[1], "all": x[2]});
    let pay_sum: u64 = st.pay.iter().map(|p| p.1).sum();
    let miners: Vec<Value> = s
        .miners
        .iter()
        .map(|m| {
            let rate = st.rates.binary_search_by(|r| r.0.cmp(&m.addr)).map_or(0, |i| st.rates[i].1.round() as u64);
            let cut = st
                .pay
                .iter()
                .find(|p| p.0 == m.addr)
                .map(|p| r4(p.1 as f64 / pay_sum.max(1) as f64));
            json!({"addr": crate::hex(&m.addr), "hashrate": rate, "shares": three(m.shares), "blocks": three(m.blocks),
                   "active_seconds": three(m.active),
                   "uptime": {"day": part(m.active[0], day_span), "week": part(m.active[1], week_span)},
                   "last_share": m.last, "cut": cut})
        })
        .collect();
    let hours: Vec<Value> = s
        .hours
        .iter()
        .map(|h| {
            let t = h.hour * HOUR;
            let seconds = if now >= t && now - t < HOUR {
                (now - t).max(1)
            } else {
                HOUR
            };
            json!({"t": t, "seconds": seconds, "work": h.work.round(), "blocks": h.blocks, "expected": r4(h.expected)})
        })
        .collect();
    let (lb, le) = s
        .hours
        .iter()
        .fold((0u64, 0.0f64), |a, h| (a.0 + h.blocks, a.1 + h.expected));
    let recent: Vec<Value> = s
        .recent
        .iter()
        .map(|b| json!({"height": b.height, "time": b.t, "addr": crate::hex(&b.addr), "effort": r4(b.effort), "reward": b.reward}))
        .collect();
    let miners_part = goose_rules::block::miners_part(st.reward, st.dev_share);
    let vault = st
        .vault
        .map(|v| json!({"height": v.height, "time": v.time, "set_aside": v.set_aside}));
    json!({"ok": true, "coin": "GOOSE", "name": name, "time": now,
           "pool": {"hashrate": st.hashrate.round() as u64, "miners": st.members, "sessions": st.sessions,
                    "miners_all_time": s.miners_all, "window_shares": st.shares,
                    "shares": three(s.shares), "blocks": three(s.blocks), "blocks_found": st.blocks_found,
                    "reward": st.reward, "miners_part": miners_part, "dev_share": st.dev_share, "hours": hours,
                    "luck_24h": {"blocks": lb, "expected": r4(le)}, "recent_blocks": recent,
                    "paid_today": {"blocks": s.today.0, "miners": s.today.2}, "vault": vault},
           "miners": miners})
}

/// `GET /pool/team` (Rust node addition, read-only): where Kessler@Home team 79 stands (mine/team.rs). The
/// answer is what the pool has; when a read of the statistics file is due it starts on a thread of its own,
/// so no caller ever waits for the statistics site.
pub fn pool_team(n: &Arc<Node>) -> (u16, Value) {
    let now = n.clock.now();
    if let Some(source) = n.team.due(now) {
        let me = n.clone();
        let read = move || {
            let got = std::panic::catch_unwind(|| crate::mine::team::read(&source, &me.lim)).unwrap_or(None);
            me.team.done(me.clock.now(), got);
        };
        if std::thread::Builder::new().name("team-stats".into()).spawn(read).is_err() {
            n.team.done(now, None);
        }
    }
    (200, n.team.answer(now))
}

/// `GET /pool/science` (Rust node addition, read-only): per-worker science speed of team 79 (mine/science.rs),
/// read and kept like `pool_team`.
pub fn pool_science(n: &Arc<Node>) -> (u16, Value) {
    let now = n.clock.now();
    if let Some(source) = n.science.due(now) {
        let me = n.clone();
        let read = move || {
            let at = me.clock.now();
            let got = std::panic::catch_unwind(|| crate::mine::science::read(&source, at, &me.lim)).unwrap_or(None);
            me.science.done(me.clock.now(), got);
        };
        if std::thread::Builder::new().name("science-stats".into()).spawn(read).is_err() {
            n.science.done(now, None);
        }
    }
    (200, n.science.answer(now))
}

pub fn pool_hello(n: &Arc<Node>, a: &Map<String, Value>, peer: &str) -> W<(u16, Value)> {
    let h = read_hello(a)?;
    let peer = peer_key(peer);
    let r = pool_call(n, move |pool, core, now, heard| {
        pool.hello(core, h.addr, &h.pk, h.expiry, &h.sig, &peer, now, heard)
    })?;
    Ok((
        200,
        json!({"ok": true, "session": r.session, "extranonce": r.extranonce.to_string(), "until": r.until.to_string()}),
    ))
}

/// Who a pool session is (its address as hex) and whether it has done work, for the report desk. An unknown or
/// ended session is a 401 `no_session`.
pub fn report_sender(n: &Arc<Node>, session: String) -> W<(String, bool)> {
    let r = pool_call(n, move |pool, _core, now, _heard| Ok(Ok(pool.who_is(&session, now))))?;
    match r {
        Some((addr, proven)) => Ok((crate::hex(&addr), proven)),
        None => Err(Refused::new("no_session", "sign in to the pool to send a report", 401)),
    }
}

/// Work for a session, but none while peers state a chain well ahead of ours (07 §3, as in mining alone): it would
/// be mined on a stale tip. Only new work waits. A job that was current when the wait began stays so until our tip
/// moves: its shares count and a block found on it is offered, as a peer may state a longer chain that it does not
/// have.
pub fn pool_work(n: &Arc<Node>, session: String) -> W<(u16, Value)> {
    let r = pool_call(n, move |pool, core, now, heard| pool.work(core, &session, now, heard))?;
    Ok((
        200,
        json!({"ok": true, "job": r.job, "header": crate::hex(&r.header), "target": crate::hex(&r.target),
               "share_target": crate::hex(&r.share_target), "height": r.height.to_string()}),
    ))
}

/// What one step of /pool/share on the core thread and its waiting caller pass to each other. The
/// item goes to one run only. A caller that stops waiting takes back what no run took, and a run
/// that comes after that gives its item back instead of handing it over; the result of the run that
/// took the item stays readable for later runs and for the caller.
pub struct Handoff<T, R> {
    inner: std::sync::Mutex<HandoffState<T, R>>,
}

struct HandoffState<T, R> {
    item: Option<T>,
    done: Option<R>,
    gave_up: bool,
}

impl<T, R: Clone> Handoff<T, R> {
    pub fn new(item: Option<T>) -> Handoff<T, R> {
        Handoff {
            inner: std::sync::Mutex::new(HandoffState {
                item,
                done: None,
                gave_up: false,
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, HandoffState<T, R>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// For a run: the item, if no other run took it and the caller still waits.
    pub fn take(&self) -> Option<T> {
        let mut g = self.state();
        if g.gave_up {
            return None;
        }
        g.item.take()
    }

    /// For a run: hands `v` to the caller; given back if the caller has stopped waiting.
    pub fn hand_over(&self, v: T) -> Option<T> {
        let mut g = self.state();
        if g.gave_up {
            return Some(v);
        }
        g.item = Some(v);
        None
    }

    pub fn set_done(&self, r: R) {
        self.state().done = Some(r);
    }

    pub fn done(&self) -> Option<R> {
        self.state().done.clone()
    }

    pub fn waiting(&self) -> bool {
        self.state().item.is_some()
    }

    /// For the caller: what is handed over (or still not taken by a run).
    pub fn collect(&self) -> Option<T> {
        self.state().item.take()
    }

    /// For the caller that stops waiting: what no run took comes back.
    pub fn give_up(&self) -> Option<T> {
        let mut g = self.state();
        g.gave_up = true;
        g.item.take()
    }
}

fn busy(detail: &str) -> Refusal {
    Refusal {
        word: "busy",
        detail: detail.into(),
    }
}

pub fn pool_share(n: &Arc<Node>, session: String, job: String, nonce: u64) -> W<(u16, Value)> {
    // the whole call ends within the handler's time: each step waits only for what is left of it
    let until = Instant::now() + Duration::from_secs_f64((n.lim.handler_seconds - 5.0).max(1.0));
    let left = || until.saturating_duration_since(Instant::now()).as_secs_f64();
    // 1. on the core thread: a checker for the hash (or busy, before anything is counted), then the
    // checks before the hash, from which the nonce counts as handed in. If this caller has stopped
    // waiting by then, the run gives the nonce and the checker back itself
    let me = n.clone();
    let first: Arc<Handoff<(PendingShare, Checker), ()>> = Arc::new(Handoff::new(None));
    let hand = first.clone();
    let r = n
        .job(Class::Entries, left(), move |core| {
            let now = me.clock.now();
            let heard = me.heard_recently();
            let mut g = me.mining();
            let Some(pool) = g.pool.as_mut() else {
                return Ok(Err(Refusal {
                    word: "not_ready",
                    detail: "this node is no pool".into(),
                }));
            };
            let Some(c) = pool.take_checker() else {
                return Ok(Err(busy("the pool is checking as many shares as it can")));
            };
            pool.behind = me.behind_peers();
            match guarded(|| pool.share_begin(core, &session, &job, nonce, now, heard)) {
                Ok(Ok(p)) => {
                    if let Some((p, c)) = hand.hand_over((p, c)) {
                        pool.share_undo(&p);
                        pool.give_checker(c);
                        return Ok(Err(busy("the share was given up")));
                    }
                    Ok(Ok(()))
                }
                Ok(Err(r)) => {
                    pool.give_checker(c);
                    Ok(Err(r))
                }
                Err(f) => {
                    pool.give_checker(c);
                    Err(f)
                }
            }
        })
        .map_err(job_refused);
    if let Err(e) = r {
        if let Some((p, c)) = first.give_up() {
            if let Some(pool) = n.mining().pool.as_mut() {
                pool.share_undo(&p);
                pool.give_checker(c);
            }
        }
        return Err(e);
    }
    r?.map_err(refused)?;
    let Some((p, mut checker)) = first.collect() else {
        return Err(refused(busy("the share was given up")));
    };
    // 2. on this caller's thread: the one proof-of-work hash (PS-1, last), never on the core thread.
    // The checker goes back here, on every path, so a refused or timed-out step 3 never loses one
    let h = catch_unwind(AssertUnwindSafe(|| checker.hash(&p.hdr, p.height)));
    {
        let mut g = n.mining();
        match (&h, g.pool.as_mut()) {
            (Err(_), Some(pool)) => pool.lost_checker(), // a checker that panicked is made anew
            (Ok(_), Some(pool)) => pool.give_checker(checker),
            (_, None) => {}
        }
        if !matches!(h, Ok(Ok(_))) {
            if let Some(pool) = g.pool.as_mut() {
                pool.share_undo(&p); // never judged: it can be handed in again
            }
        }
    }
    let h = match h {
        Ok(Ok(h)) => h,
        Ok(Err(e)) => {
            log::error(&format!("the pool cannot check a share: {e}"));
            return Err(refused(Refusal { word: "busy", detail: "the pool cannot check shares now".into() }));
        }
        Err(_) => {
            log::error("a bug of the pool's share check, caught at the border of a call");
            return Err(refused(Refusal { word: "busy", detail: "the pool failed".into() }));
        }
    };
    // 3. on the core thread: the count, and the block if it is one (a block goes ahead of entries).
    // The share goes to the one run that takes it. While no run has taken it, a block is tried again
    // (not after a stop is asked for); when this caller stops waiting, a share no run took can be
    // handed in again, and the answer of a run that took it is given if it has finished
    let block = p.is_block(&h);
    let cls = if block { Class::Blocks } else { Class::Entries };
    let slot: Arc<Handoff<PendingShare, Result<bool, Refusal>>> = Arc::new(Handoff::new(Some(p)));
    let mut again = false;
    loop {
        let me = n.clone();
        let mine = slot.clone();
        let r = n
            .job(cls, left(), move |core| {
                let Some(p) = mine.take() else {
                    return Ok(mine.done().unwrap_or_else(|| Err(busy("the share was given up"))));
                };
                let now = me.clock.now();
                let mut g = me.mining();
                let Some(pool) = g.pool.as_mut() else {
                    return Ok(Err(Refusal {
                        word: "not_ready",
                        detail: "this node is no pool".into(),
                    }));
                };
                let r = guarded(|| pool.share_end(core, p, h, now))?;
                mine.set_done(r.clone());
                if let (Ok(true), Some(id)) = (&r, pool.block_id) {
                    // announced here, so that a block is announced also when its caller has stopped waiting
                    if let Some(raw) = core.block(&id)? {
                        me.relay_block(&raw);
                    }
                }
                Ok(r)
            })
            .map_err(job_refused);
        let e = match r {
            Ok(r) => return Ok((200, json!({"ok": true, "block": r.map_err(refused)?}))),
            Err(e) => e,
        };
        if block && slot.waiting() && !n.stopping() && left() > 0.1 {
            if !again {
                log::warn("the node is busy: the pool tries its block again");
                again = true;
            }
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let Some(p) = slot.give_up() else {
            // a run has the share: its answer if it has finished, else busy (it is counted there)
            return match slot.done() {
                Some(r) => Ok((200, json!({"ok": true, "block": r.map_err(refused)?}))),
                None => Err(e),
            };
        };
        if block {
            log::error(&format!(
                "the pool lost a block at height {}: the node stayed busy",
                p.height
            ));
        }
        if let Some(pool) = n.mining().pool.as_mut() {
            pool.share_undo(&p);
        }
        return Err(e);
    }
}
