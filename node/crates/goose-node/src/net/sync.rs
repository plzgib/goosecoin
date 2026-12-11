//! Catching up and news (brief: "Peers and sync"; INTERFACE §2; net/sync.py).
//!
//! One coordinator thread and PEERS_OUT fetcher threads, a fixed number, never one for each peer or
//! request. A peer has at most one task at a time. Everything a peer says goes through the core's
//! offers: sync decides nothing about validity and trusts no `height`, `work` or `ready` a peer
//! states. They only decide whom to ask.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use serde_json::{json, Map, Value};

use goose_rules::codec::HEADER_LEN;

use crate::{Id, Res};

use super::client::{fetch_lists, fetch_pinned, post_json_response_for, resolve_matching_ip, PeerError};
use super::guard::log;
use super::jobs::{Class, JobErr};
use super::json::{ListSpec, Parsed};
use super::limits::NetLimits;
use super::node::{Node, BEHIND_BLOCKS};
use super::peers::PendingProbe;
use super::wire;

const HEADER_BATCH: u64 = 3000;
const BODY_RUN_BYTES: usize = 4_000_000;
const INFO_MAX: usize = 8192;
const LISTING_MAX: usize = 6008 * 70 + 4096;
const HEADERS_ANSWER_MAX: usize = HEADER_BATCH as usize * 392 + 4096;
const BLOCKS_ANSWER_MAX: usize = 2 * BODY_RUN_BYTES + 65536;
/// Re-announce our `--advertise` URL to each active peer every 30 minutes.
const ANNOUNCE_EVERY: f64 = 1800.0;
/// Backoff before retrying a peer announcement after `429` busy.
const ANNOUNCE_BUSY_BACKOFF: f64 = 120.0;
/// Backoff before retrying a peer announcement after an error or non-200 status.
const ANNOUNCE_ERR_BACKOFF: f64 = 300.0;

/// Why a task ends early.
enum Stop {
    /// the peer failed (a kind of PeerError)
    Peer(PeerError),
    /// the core was busy or too slow for this step; try later
    Skip,
}

impl From<PeerError> for Stop {
    fn from(e: PeerError) -> Stop {
        Stop::Peer(e)
    }
}

type S<T> = Result<T, Stop>;

fn bad_answer(d: &str) -> Stop {
    Stop::Peer(PeerError::new("bad_answer", d))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Task {
    Poll,
    Push,
}

/// Validated `/p2p/info` fields shared by both normal sync polls and announcement probes.
struct PeerInfo {
    chain: Vec<u8>,
    proto: i64,
    height: u64,
    work: goose_rules::bigint::U512,
    tip_id: Vec<u8>,
    their_time: u64,
    versions: Vec<u8>,
}

fn parse_peer_info(info: &Map<String, Value>) -> Option<PeerInfo> {
    if info.get("ok") != Some(&Value::Bool(true)) {
        return None;
    }
    let g = |k: &str| info.get(k).cloned().unwrap_or(Value::Null);
    let parsed = (|| -> wire::W<PeerInfo> {
        let chain = wire::hexbytes(&g("chain_id"), "chain_id", Some(32), None, 1)?;
        let proto = match g("proto") {
            Value::Number(x) if x.as_i64().is_some() => x.as_i64().unwrap(),
            _ => return Err(wire::bad("proto")),
        };
        let height = wire::decimal(&g("height"), "height", 20, None)?;
        let work = wire::decimal_big(&g("work"), "work", 90)?;
        let tip_id = wire::hexbytes(&g("tip"), "tip", Some(32), None, 1)?;
        let their_time = wire::decimal(&g("time"), "time", 20, None)?;
        let versions = wire::hexbytes(&g("versions"), "versions", Some(32), None, 1)?;
        Ok(PeerInfo { chain, proto, height, work, tip_id, their_time, versions })
    })();
    parsed.ok()
}

/// RAII guard ensuring an in-flight probe slot is always released on panic or early shutdown.
struct ProbeGuard<'a> {
    node: &'a Arc<Node>,
    probe: PendingProbe,
    active: bool,
}

impl<'a> ProbeGuard<'a> {
    fn new(node: &'a Arc<Node>, probe: PendingProbe) -> Self {
        Self { node, probe, active: true }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for ProbeGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            self.node.peers.cancel_probe(&self.probe);
        }
    }
}

struct Queue {
    items: VecDeque<Option<(Task, String)>>,
}

/// The warnings peers can cause. Each is tied to the peers that cause it.
#[derive(Default)]
struct Alarms {
    /// peers that showed another chain (they are not asked again), and when
    other_chain: IndexMap<String, Instant>,
    /// asked peers whose version schedule differs from ours
    versions: IndexMap<String, ()>,
}

/// How long the stated work of peers has held the node back since a peer last backed it.
#[derive(Default)]
struct Held {
    seconds: f64,
    /// when it was last counted (`mono`)
    at: f64,
}

/// Counts an offer of headers as being checked until it is dropped, also when the task panics.
struct Checking<'a>(&'a AtomicUsize);

impl<'a> Checking<'a> {
    fn new(n: &'a AtomicUsize) -> Checking<'a> {
        n.fetch_add(1, Ordering::SeqCst);
        Checking(n)
    }
}

impl Drop for Checking<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The most urls each of the per-peer maps holds.
const MAP_MAX: usize = 64;
/// The most buckets the pace map holds.
const PACE_MAX: usize = 1024;

pub struct Sync {
    lim: NetLimits,
    stop: AtomicBool,
    wake_flag: Mutex<bool>,
    wake_cv: Condvar,
    probe_flag: Mutex<bool>,
    probe_cv: Condvar,
    q: Mutex<Queue>,
    q_cv: Condvar,
    alarms: Mutex<Alarms>,
    pushed: Mutex<HashMap<String, IndexMap<Id, ()>>>,
    pace: Mutex<HashMap<(String, bool), (f64, Instant)>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    held: Mutex<Held>,
    /// offers of headers being checked now
    checking: AtomicUsize,
}

fn points_of(kind: &str) -> u32 {
    match kind {
        "too_large" | "bad_answer" | "redirect" => 50,
        "private" => 100,
        "timeout" => 10,
        _ => 0,
    }
}

impl Sync {
    pub fn new(lim: &NetLimits) -> Sync {
        Sync {
            lim: lim.clone(),
            stop: AtomicBool::new(false),
            wake_flag: Mutex::new(false),
            wake_cv: Condvar::new(),
            probe_flag: Mutex::new(false),
            probe_cv: Condvar::new(),
            q: Mutex::new(Queue { items: VecDeque::new() }),
            q_cv: Condvar::new(),
            alarms: Mutex::new(Alarms::default()),
            pushed: Mutex::new(HashMap::new()),
            pace: Mutex::new(HashMap::new()),
            threads: Mutex::new(Vec::new()),
            held: Mutex::new(Held::default()),
            checking: AtomicUsize::new(0),
        }
    }

    /// The stated work of peers has held the node back for `claim_seconds` and none of them has backed it:
    /// it counts again once one does. This is for all peers together, so that a row of peers, or one under
    /// many names, gets no more time than one.
    pub fn claims_spent(&self) -> bool {
        self.held.lock().unwrap().seconds > self.lim.claim_seconds
    }

    /// Counts the time since the last call if a peer states a chain well ahead (`ahead`), but not while
    /// headers are checked: that is this node's own time. At most a second a call (a computer that slept).
    /// Returns true when the time has just run out.
    fn count_held(&self, mono: f64, ahead: bool) -> bool {
        let mut h = self.held.lock().unwrap();
        let dt = (mono - h.at).clamp(0.0, 1.0);
        h.at = mono;
        if !ahead || self.checking.load(Ordering::SeqCst) > 0 || h.seconds > self.lim.claim_seconds {
            return false;
        }
        h.seconds += dt;
        h.seconds > self.lim.claim_seconds
    }

    pub fn start(&self, node: &Arc<Node>) {
        let mut th = self.threads.lock().unwrap();
        let n = node.clone();
        th.push(std::thread::Builder::new().name("sync-main".into()).spawn(move || coordinator(&n)).unwrap());
        for i in 0..self.lim.peers_out {
            let n = node.clone();
            th.push(std::thread::Builder::new().name(format!("sync-{i}")).spawn(move || fetcher(&n)).unwrap());
        }
        // Dedicated probe workers: async DNS + pinned /p2p/info verification never touches HTTP
        // server workers or the PEERS_OUT sync fetcher threads.
        let probe_workers = if self.lim.peers_out >= 4 { 2 } else { 1 };
        for i in 0..probe_workers {
            let n = node.clone();
            th.push(
                std::thread::Builder::new()
                    .name(format!("sync-probe-{i}"))
                    .spawn(move || probe_worker(&n))
                    .unwrap(),
            );
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake();
        self.wake_probes();
        {
            let mut q = self.q.lock().unwrap();
            for _ in 0..self.lim.peers_out {
                q.items.push_front(None);
            }
            self.q_cv.notify_all();
        }
        let hs: Vec<JoinHandle<()>> = self.threads.lock().unwrap().drain(..).collect();
        let end = Instant::now() + Duration::from_secs(5);
        for h in hs {
            // a fetcher in the middle of a request ends within its client deadlines; do not wait longer
            while !h.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            if h.is_finished() {
                let _ = h.join();
            }
        }
    }

    pub fn wake(&self) {
        *self.wake_flag.lock().unwrap() = true;
        self.wake_cv.notify_all();
    }

    pub fn wake_probes(&self) {
        *self.probe_flag.lock().unwrap() = true;
        self.probe_cv.notify_all();
    }

    /// The warnings that peers cause now: `asked` are the peers asked at the moment.
    pub fn alarm_words(&self, asked: &[String]) -> Vec<String> {
        let keep = Duration::from_secs_f64(self.lim.alarm_keep_seconds);
        let mut a = self.alarms.lock().unwrap();
        a.other_chain.retain(|_, t| t.elapsed() < keep);
        let mut out = Vec::new();
        if !a.other_chain.is_empty() {
            out.push("other_chain".to_string());
        }
        if a.versions.keys().any(|u| asked.contains(u)) {
            out.push("versions_differ".to_string());
        }
        out
    }

    /// A peer is gone: what is kept for its address goes too.
    fn forget(&self, url: &str) {
        let mut pace = self.pace.lock().unwrap();
        pace.remove(&(url.to_string(), false));
        pace.remove(&(url.to_string(), true));
        drop(pace);
        self.pushed.lock().unwrap().remove(url);
        self.alarms.lock().unwrap().versions.shift_remove(url);
    }

    /// How many peers' entries the sync keeps (for tests and the status of memory use).
    pub fn tracked_peers(&self) -> usize {
        self.pace.lock().unwrap().len() + self.pushed.lock().unwrap().len() + self.alarms.lock().unwrap().versions.len()
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn put(&self, t: Task, url: String) {
        self.q.lock().unwrap().items.push_back(Some((t, url)));
        self.q_cv.notify_one();
    }

    /// Stay under the rate limit the peer applies to us (INTERFACE §6): a bucket of the same size
    /// and speed, read and post apart.
    fn pace(&self, url: &str, post: bool) {
        let rate = if post { self.lim.rate_post } else { self.lim.rate_read };
        let cap = rate * self.lim.burst_factor;
        let key = (url.to_string(), post);
        loop {
            let now = Instant::now();
            let wait = {
                let mut g = self.pace.lock().unwrap();
                if g.len() >= PACE_MAX && !g.contains_key(&key) {
                    // a bucket idle for a full refill is full again: it can go without a change
                    let full = Duration::from_secs_f64(cap / rate);
                    g.retain(|_, (_, last)| now.duration_since(*last) < full);
                    if g.len() >= PACE_MAX {
                        g.clear();
                    }
                }
                let (tokens, last) = g.get(&key).copied().unwrap_or((cap, now));
                let tokens = cap.min(tokens + now.duration_since(last).as_secs_f64() * rate);
                if tokens >= 1.0 {
                    g.insert(key, (tokens - 1.0, now));
                    return;
                }
                g.insert(key.clone(), (tokens, now));
                (1.0 - tokens) / rate
            };
            std::thread::sleep(Duration::from_secs_f64(wait.min(1.0)));
        }
    }
}

// ------------------------------------------------------------ the threads

fn coordinator(n: &Arc<Node>) {
    let s = n.sync.as_ref().unwrap();
    while !s.stopping() {
        {
            let g = s.wake_flag.lock().unwrap();
            let (mut g, _) = s.wake_cv.wait_timeout_while(g, Duration::from_millis(500), |w| !*w).unwrap();
            *g = false;
        }
        if s.stopping() {
            return;
        }
        if s.count_held(n.clock.mono(), n.stated_ahead()) {
            log::warn("peers state a longer chain and have not shown it: the node no longer waits for it");
        }
        for u in n.peers.take_due(n.peers.mono()) {
            s.put(Task::Poll, u);
        }
        for u in n.peers.take_evicted() {
            gone(n, &u);
        }
        for u in n.peers.take_pushable() {
            s.put(Task::Push, u);
        }
    }
}

fn probe_worker(n: &Arc<Node>) {
    let s = n.sync.as_ref().unwrap();
    loop {
        if s.stopping() {
            return;
        }
        let Some(probe) = n.peers.take_probe() else {
            let g = s.probe_flag.lock().unwrap();
            let (mut g, _) = s
                .probe_cv
                .wait_timeout_while(g, Duration::from_millis(500), |w| !*w && !s.stopping())
                .unwrap();
            *g = false;
            continue;
        };
        let mut guard = ProbeGuard::new(n, probe.clone());
        if s.stopping() {
            return;
        }
        log::debug(&format!("task probe {}", log::esc(&probe.url, 200)));
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            probe_announced(n, &probe)
        }));
        let (verified_ip, ok, other_chain) = match outcome {
            Ok(res) => res,
            Err(_) => {
                log::error("sync probe task failed");
                (None, false, false)
            }
        };
        let promoted = n.peers.finish_probe(&probe, verified_ip, ok, other_chain);
        guard.disarm();
        if promoted {
            s.wake();
        }
    }
}

fn fetcher(n: &Arc<Node>) {
    let s = n.sync.as_ref().unwrap();
    loop {
        let item = {
            let mut q = s.q.lock().unwrap();
            loop {
                if let Some(x) = q.items.pop_front() {
                    break x;
                }
                q = s.q_cv.wait(q).unwrap();
            }
        };
        let Some((kind, url)) = item else { return };
        if s.stopping() {
            return;
        }
        log::debug(&format!("task {} {}", if kind == Task::Poll { "poll" } else { "push" }, log::esc(&url, 200)));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match kind {
            Task::Poll => poll(n, &url),
            Task::Push => push(n, &url),
        }));
        match r {
            Ok(Ok(())) => {}
            Ok(Err(Stop::Peer(e))) => failed(n, &url, &e),
            Ok(Err(Stop::Skip)) => n.peers.schedule(&url),
            Err(_) => {
                log::error("sync task failed");
                let dropped = n.peers.fail(&url, 0);
                n.peers.backoff(&url);
                if dropped {
                    gone(n, &url);
                }
            }
        }
        n.peers.with(&url, |p| p.busy = false);
        s.wake();
    }
}

// ------------------------------------------------------------ outcomes

fn failed(n: &Arc<Node>, url: &str, e: &PeerError) {
    log::info(&format!("peer {}: {}", log::esc(url, 200), log::esc(&e.to_string(), 200)));
    if e.kind == "busy" {
        // 429 or 503: the peer is busy, not wrong
        n.peers.schedule(url);
        return;
    }
    let dropped = n.peers.fail(url, points_of(e.kind));
    n.peers.backoff(url);
    if dropped {
        gone(n, url);
    }
}

fn gone(n: &Arc<Node>, url: &str) {
    if let Some(s) = &n.sync {
        s.forget(url);
    }
    let was = n
        .peers
        .with(url, |p| {
            p.claim = None;
            std::mem::replace(&mut p.connected, false)
        })
        .unwrap_or(true);
    if was {
        let peer = Some(url.to_string());
        let _ = job(n, Class::Control, move |c| {
            c.peer_gone(&peer);
            Ok(())
        });
    }
}

fn penalise(n: &Arc<Node>, url: &str, points: u32) {
    if points > 0 && n.peers.penalise(url, points) {
        gone(n, url);
    }
}

// ------------------------------------------------------------ talking

fn job<T: Send + 'static>(
    n: &Arc<Node>,
    cls: Class,
    f: impl FnOnce(&mut crate::core::Core) -> Result<T, crate::Fault> + Send + 'static,
) -> S<T> {
    match n.job(cls, 30.0, f) {
        Ok(v) => Ok(v),
        Err(JobErr::Busy) | Err(JobErr::Timeout) | Err(JobErr::Fault(_)) => Err(Stop::Skip),
    }
}

fn call(n: &Arc<Node>, url: &str, method: &str, target: &str, obj: Option<Value>, max_bytes: usize, ok404: bool) -> S<Option<Map<String, Value>>> {
    Ok(call_lists(n, url, method, target, obj, max_bytes, ok404, &[])?.map(|p| p.obj))
}

/// [`call`] for an answer with lists of hex texts, read straight into bytes.
#[allow(clippy::too_many_arguments)]
fn call_lists(
    n: &Arc<Node>,
    url: &str,
    method: &str,
    target: &str,
    obj: Option<Value>,
    max_bytes: usize,
    ok404: bool,
    lists: &[ListSpec],
) -> S<Option<Parsed>> {
    let s = n.sync.as_ref().unwrap();
    let Some(t) = n.peers.target(url) else { return Err(Stop::Skip) };
    s.pace(url, method == "POST");
    let (status, out, ip) =
        fetch_lists(&t.scheme, &t.host, t.port, method, target, obj.as_ref(), max_bytes, t.public_only, &n.lim, lists)?;
    if let Some(ip) = ip {
        n.peers.with(url, |p| p.ip = Some(ip.to_string()));
    }
    if status == 404 && ok404 {
        return Ok(None);
    }
    if status == 429 || status == 503 {
        return Err(PeerError::new("busy", format!("answer {status}")).into());
    }
    if status != 200 {
        return Err(PeerError::new("status", format!("answer {status}")).into());
    }
    Ok(Some(out))
}

fn get(n: &Arc<Node>, url: &str, target: &str, max_bytes: usize) -> S<Map<String, Value>> {
    Ok(call(n, url, "GET", target, None, max_bytes, false)?.unwrap())
}

fn get_lists(n: &Arc<Node>, url: &str, target: &str, max_bytes: usize, lists: &[ListSpec]) -> S<Parsed> {
    Ok(call_lists(n, url, "GET", target, None, max_bytes, false, lists)?.unwrap())
}

fn post(n: &Arc<Node>, url: &str, target: &str, obj: Value, max_bytes: usize) -> S<Map<String, Value>> {
    Ok(call(n, url, "POST", target, Some(obj), max_bytes, false)?.unwrap())
}

fn peer_ip(n: &Arc<Node>, url: &str) -> Option<String> {
    n.peers.with(url, |p| p.ip.clone()).flatten()
}

fn after_peer(n: &Arc<Node>, url: &str, res: &Res, kind: &'static str, payload: &[u8], relay: bool) {
    penalise(n, url, res.penalty);
    n.log_events(&res.events, None);
    if relay && res.relay && matches!(kind, "block" | "tx" | "snapshot") {
        // never back to where it came from
        let ip = peer_ip(n, url);
        n.peers.post_news(kind, payload, ip.as_deref(), Some(url));
    }
}

// ------------------------------------------------------------ a poll

fn poll(n: &Arc<Node>, url: &str) -> S<()> {
    let s = n.sync.as_ref().unwrap();
    let info = get(n, url, "/p2p/info", INFO_MAX)?;
    let Some(PeerInfo { chain, proto, height, work, tip_id, their_time, versions }) = parse_peer_info(&info) else {
        return Err(bad_answer("info"));
    };
    if chain[..] != n.params.chain_id()[..] {
        log::warn(&format!("peer {} is on another chain and is not asked again", log::esc(url, 200)));
        {
            let mut a = s.alarms.lock().unwrap();
            a.other_chain.shift_remove(url);
            a.other_chain.insert(url.to_string(), Instant::now());
            while a.other_chain.len() > MAP_MAX {
                a.other_chain.shift_remove_index(0);
            }
        }
        n.peers.mark_other_chain(url);
        gone(n, url);
        return Ok(());
    }
    if proto != 1 {
        return Err(PeerError::new("status", "a protocol this node does not speak").into());
    }
    let differs = versions[..] != n.versions[..];
    let new = {
        let mut a = s.alarms.lock().unwrap();
        if differs {
            let new = a.versions.insert(url.to_string(), ()).is_none();
            while a.versions.len() > MAP_MAX {
                a.versions.shift_remove_index(0);
            }
            new
        } else {
            a.versions.shift_remove(url);
            false
        }
    };
    if new {
        log::warn(&format!("peer {} has another version schedule", log::esc(url, 200)));
    }
    let ip = peer_ip(n, url);
    if !n.peers.ok(url, ip.as_deref()) {
        // another asked peer is at this address: one is enough
        gone(n, url);
        return Ok(());
    }
    // the claim first: a reader that sees `heard` must also see how far ahead the peer says it is
    n.peers.with(url, |p| {
        p.info = Some((height.to_string(), work.to_decimal(), crate::hex(&tip_id)));
        p.claim = Some((height, work));
    });
    n.heard();
    let now = n.clock.now();
    let connected = n.peers.with(url, |p| p.connected).unwrap_or(false);
    if !connected {
        if !n.peers.asked(url) {
            return Ok(()); // pushed out of the asked set while this poll ran
        }
        let peer = Some(url.to_string());
        job(n, Class::Control, move |c| {
            c.peer_connected(&peer, true, now);
            Ok(())
        })?;
        n.peers.with(url, |p| p.connected = true);
        if !n.peers.asked(url) {
            // pushed out meanwhile: the core is told it is gone
            gone(n, url);
            return Ok(());
        }
    }
    let peer = Some(url.to_string());
    let clock_now = n.clock.now();
    job(n, Class::Control, move |c| {
        c.peer_clock(&peer, their_time as i64, clock_now);
        Ok(())
    })?;
    // 07 §2: the node leaves its chain only for one with more work; on equal work it keeps its own.
    // So a peer whose other tip has the same work is neither followed nor pushed to.
    let tip = n.tip();
    n.peers.with(url, |p| p.gave = (0, 0));
    if work > tip.work {
        let r = catch_up(n, url);
        let nothing = n.peers.with(url, |p| p.gave == (0, 0)).unwrap_or(false);
        if nothing && matches!(r, Err(Stop::Peer(_))) && n.peers.unbacked(url) {
            gone(n, url);
        }
        r?;
    } else {
        n.peers.with(url, |p| {
            p.empty = 0;
            p.unbacked = 0;
        });
        if work < tip.work {
            push_behind(n, url)?;
        }
    }
    bodies(n, url)?;
    waiting(n, url)?;
    if n.discovery {
        if let Some(my_url) = n.advertise_url() {
            announce_self(n, url, &my_url);
        }
        if n.peers.random() < 0.25 {
            learn(n, url)?;
        }
    }
    n.peers.schedule(url);
    Ok(())
}

/// Announce this node's `--advertise` URL to an active peer via `POST /p2p/peers`.
/// Best-effort: older nodes that return 404/405 (or 400 "method not allowed") are remembered as
/// unsupported, capacity rejections (429/503) use short backoff, and errors never fail sync.
fn announce_self(n: &Arc<Node>, url: &str, my_url: &str) {
    let now = n.peers.mono();
    let due = n.peers.with(url, |p| {
        !p.announce_unsupported && p.announce_next.is_none_or(|next| now >= next)
    });
    if due != Some(true) {
        return;
    }
    let Some(t) = n.peers.target(url) else { return };
    let s = n.sync.as_ref().unwrap();
    s.pace(url, true);
    match post_json_response_for(
        &t.scheme,
        &t.host,
        t.port,
        "/p2p/peers",
        &json!({"url": my_url}),
        t.public_only,
        &n.lim,
    ) {
        Ok((200, _)) => {
            n.peers.with(url, |p| p.announce_next = Some(now + ANNOUNCE_EVERY));
        }
        Ok((404 | 405, _)) => {
            n.peers.with(url, |p| p.announce_unsupported = true);
        }
        Ok((400, ref raw))
            if String::from_utf8_lossy(raw)
                .to_ascii_lowercase()
                .contains("method not allowed") =>
        {
            // Upstream goosenode returns 400 ("method not allowed for this call") when a path exists
            // for GET (/p2p/peers) but not POST.
            n.peers.with(url, |p| p.announce_unsupported = true);
        }
        Ok((429 | 503, _)) => {
            n.peers.with(url, |p| p.announce_next = Some(now + ANNOUNCE_BUSY_BACKOFF));
        }
        Ok((status, _)) => {
            log::debug(&format!("announce to {} returned status {status}", log::esc(url, 200)));
            n.peers.with(url, |p| p.announce_next = Some(now + ANNOUNCE_ERR_BACKOFF));
        }
        Err(e) => {
            log::debug(&format!(
                "announce to {} failed: {}",
                log::esc(url, 200),
                log::esc(&e.to_string(), 200)
            ));
            n.peers.with(url, |p| p.announce_next = Some(now + ANNOUNCE_ERR_BACKOFF));
        }
    }
}

/// Verify an announced candidate on a dedicated probe worker: first resolve `host` (if not a literal
/// IP) and confirm caller-IP binding + public-only rules, then probe `GET /p2p/info` pinned to the
/// matched IP and validate the full `/p2p/info` response contract.
/// Returns `(verified_ip, verified_ok, other_chain)`.
fn probe_announced(n: &Arc<Node>, probe: &PendingProbe) -> (Option<IpAddr>, bool, bool) {
    let Ok(verified_ip) = resolve_matching_ip(&probe.host, probe.port, probe.caller_ip, probe.public_only) else {
        return (None, false, false);
    };
    let mut probe_lim = n.lim.clone();
    probe_lim.client_head_seconds = probe_lim.client_head_seconds.min(5.0);
    probe_lim.client_body_seconds = probe_lim.client_body_seconds.min(5.0);
    probe_lim.client_total_seconds = probe_lim.client_total_seconds.min(10.0);
    let Ok((status, info, _)) = fetch_pinned(
        &probe.scheme,
        &probe.host,
        probe.port,
        verified_ip,
        "GET",
        "/p2p/info",
        None,
        INFO_MAX,
        probe.public_only,
        &probe_lim,
    ) else {
        return (Some(verified_ip), false, false);
    };
    if status != 200 {
        return (Some(verified_ip), false, false);
    }
    let Some(pi) = parse_peer_info(&info) else {
        return (Some(verified_ip), false, false);
    };
    if pi.chain[..] != n.params.chain_id()[..] {
        log::debug(&format!("announced peer {} is on another chain", log::esc(&probe.url, 200)));
        return (Some(verified_ip), false, true);
    }
    if pi.proto != 1 || pi.versions[..] != n.versions[..] {
        return (Some(verified_ip), false, false);
    }
    (Some(verified_ip), true, false)
}

/// The peer gave new headers or new blocks. BEHIND_BLOCKS of either in one poll back what it states: a peer
/// that only passes on the block just found elsewhere must not be able to hold the node back with it.
fn gave(n: &Arc<Node>, url: &str, headers: u64, blocks: u64) {
    let backed = n.peers.with(url, |p| {
        p.gave.0 += headers;
        p.gave.1 += blocks;
        let backed = p.gave.0.max(p.gave.1) >= BEHIND_BLOCKS;
        if backed {
            p.unbacked = 0;
        }
        backed
    });
    if let (Some(true), Some(s)) = (backed, &n.sync) {
        s.held.lock().unwrap().seconds = 0.0;
    }
}

fn learn(n: &Arc<Node>, url: &str) -> S<()> {
    let out = get(n, url, "/p2p/peers", 32 * 140 + 4096)?;
    let Some(Value::Array(lst)) = out.get("peers") else { return Err(bad_answer("peers")) };
    let mut taken = 0;
    for u in lst.iter().take(n.lim.peers_answer_max) {
        if let Value::String(u) = u {
            if n.peers.learn(u, url) {
                taken += 1;
                if taken >= n.lim.peers_per_answer {
                    break;
                }
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------ catching up

/// The ids of our own chain to give to `locate`: the tip, then steps back that double (1, 2, 4,
/// ...) and the first block (INTERFACE §2). Returns [(height, id)].
fn locate_ids(n: &Arc<Node>) -> S<Vec<(u64, Id)>> {
    let tip = n.tip();
    let g0 = n.params.genesis_height;
    let mut hs = vec![tip.height];
    let (mut step, mut h) = (1u64, tip.height);
    while h > g0 + step && hs.len() < n.lim.locate_ids_max - 1 {
        h -= step;
        hs.push(h);
        step *= 2;
    }
    if *hs.last().unwrap() != g0 {
        hs.push(g0);
    }
    let hs2 = hs.clone();
    let got = job(n, Class::Reads, move |c| hs2.iter().map(|&x| c.id_at(x)).collect::<Result<Vec<_>, _>>())?;
    Ok(hs.into_iter().zip(got).filter_map(|(x, i)| i.map(|i| (x, i))).collect())
}

/// Ask the peer where our chain and its chain part. Returns the height after the answer.
fn locate(n: &Arc<Node>, url: &str) -> S<u64> {
    let pairs = locate_ids(n)?;
    let ids: Vec<String> = pairs.iter().map(|(_, i)| crate::hex(i)).collect();
    let out = post(n, url, "/p2p/locate", json!({"ids": ids}), INFO_MAX)?;
    let g = |k: &str| out.get(k).cloned().unwrap_or(Value::Null);
    let lid = wire::hexbytes(&g("id"), "id", Some(32), None, 1).map_err(|_| bad_answer("locate"))?;
    let lh = wire::decimal(&g("height"), "height", 20, None).map_err(|_| bad_answer("locate"))?;
    if !pairs.iter().any(|(h, i)| *h == lh && i[..] == lid[..]) {
        return Err(bad_answer("locate answers with a block that was not offered"));
    }
    Ok(lh + 1)
}

/// The list of this key of an answer, as bytes (its bounds were given when the answer was parsed).
fn hexlist_of(out: &mut Parsed, key: &str, what: &str) -> S<Vec<Vec<u8>>> {
    out.take(key).map_err(|_| bad_answer(what))
}

/// How many headers at the start of an offer the core already held.
fn leading_known(res: &Res) -> u64 {
    res.items.iter().take_while(|it| it.status == "known").count() as u64
}

/// INTERFACE §2, "Catching up". The headers from the height after the `locate` answer are offered
/// as ONE sequence (at most 3,000 a call): 07 §2 takes a branch that forks off the node's chain only
/// so, from the fork point, and only when the sequence has more work than the tip.
fn catch_up(n: &Arc<Node>, url: &str) -> S<()> {
    let s = n.sync.as_ref().unwrap();
    let deadline = n.clock.mono() + 40.0;
    let mut frm = locate(n, url)?;
    let mut refetched = false;
    while !s.stopping() && n.clock.mono() < deadline {
        let mut spec = ListSpec::new("headers", HEADER_BATCH as usize);
        spec.exact = Some(HEADER_LEN);
        let mut out = get_lists(n, url, &format!("/p2p/headers?from={frm}&count={HEADER_BATCH}"), HEADERS_ANSWER_MAX, &[spec])?;
        let hbs = hexlist_of(&mut out, "headers", "a header that is not hex")?;
        if hbs.is_empty() {
            // a peer that states more work than ours and has no headers to show for it: points, and
            // it is asked less often (a named peer is never dropped for it, INTERFACE §2)
            n.peers.with(url, |p| p.empty += 1);
            penalise(n, url, 20);
            return Ok(());
        }
        let now = n.clock.now();
        let peer = Some(url.to_string());
        let checking = Checking::new(&s.checking);
        let r = n.offer_headers(&peer, hbs.clone(), now, 30.0, None, &|| s.stopping());
        drop(checking);
        let res = match r {
            Ok(r) => r,
            Err(_) => return Err(Stop::Skip),
        };
        after_peer(n, url, &res, "headers", &[], true);
        // Issue 209: a peer's stated work holds this node back (`in_step`) only while the peer backs it. New
        // headers back it. Headers the node already holds back it only while bodies are still to come.
        if res.status == "accepted" {
            n.peers.with(url, |p| p.empty = 0);
            gave(n, url, (hbs.len() as u64).saturating_sub(leading_known(&res)), 0);
        } else if res.status == "known" {
            // bodies are still to come for headers THIS peer gave: the work it states is real, not a claim
            let (params, batch, who) = (n.params.clone(), hbs.clone(), peer.clone());
            let pending = job(n, Class::Reads, move |c| {
                Ok(batch.iter().any(|h| {
                    c.missing.get(&goose_rules::codec::block_id(&params, h)).is_some_and(|m| m.from.contains_key(&who))
                }))
            })?;
            if !pending {
                n.peers.with(url, |p| p.empty += 1);
                return Ok(());
            }
            n.peers.with(url, |p| p.empty = 0);
        }
        if !matches!(res.status, "accepted" | "known") {
            // `dropped`: what of the branch is in this batch has no more work than the tip. If the
            // batch was full and began with headers the node holds, the branch starts later: ask once
            // more from the first new header, so that the sequence is the branch's first 3,000.
            let known = leading_known(&res);
            if res.status == "dropped" && hbs.len() as u64 == HEADER_BATCH && known > 0 && !refetched {
                refetched = true;
                frm += known;
                continue;
            }
            // headers that carry no more work than the tip back no claim of more
            n.peers.with(url, |p| p.empty += 1);
            return Ok(());
        }
        bodies(n, url)?;
        frm += hbs.len() as u64;
        if (hbs.len() as u64) < HEADER_BATCH {
            return Ok(());
        }
    }
    Ok(())
}

/// INTERFACE §2, "A peer that is behind": locate, post our headers from the height after the answer
/// (at most 3,000 a call, in order), then the blocks whose bodies it lacks.
fn push_behind(n: &Arc<Node>, url: &str) -> S<()> {
    let s = n.sync.as_ref().unwrap();
    let deadline = n.clock.mono() + 40.0;
    let mut frm = locate(n, url)?;
    log::debug(&format!("peer {} is behind: sending headers from height {frm}", log::esc(url, 200)));
    while !s.stopping() && n.clock.mono() < deadline {
        let f2 = frm;
        let hbs = job(n, Class::Reads, move |c| c.headers_from(f2, HEADER_BATCH))?;
        if hbs.is_empty() {
            return Ok(());
        }
        let hx: Vec<String> = hbs.iter().map(|h| crate::hex(h)).collect();
        let out = post(n, url, "/p2p/headers", json!({"headers": hx}), 2 * HEADER_BATCH as usize * 70 + 4096)?;
        let want = match out.get("want") {
            None => Vec::new(),
            Some(Value::Array(a)) if a.len() <= HEADER_BATCH as usize => a.clone(),
            _ => return Err(bad_answer("want")),
        };
        let mut ids: Vec<Id> = want
            .iter()
            .map(|w| wire::id32(w, "want"))
            .collect::<Result<_, _>>()
            .map_err(|_| bad_answer("want"))?;
        let st = out.get("status").and_then(Value::as_str).unwrap_or("");
        if !matches!(st, "accepted" | "known") {
            return Ok(());
        }
        if ids.is_empty() {
            ids = bodies_to_push(n, url, frm, frm + hbs.len() as u64)?;
        }
        for bid in ids {
            let blk = job(n, Class::Reads, move |c| c.block(&bid))?;
            let Some(blk) = blk else { continue };
            let o = post(n, url, "/p2p/block", json!({"block": crate::hex(&blk)}), 8192)?;
            log::debug(&format!("block to {}: {}", log::esc(url, 200), o.get("status").map(|v| v.to_string()).unwrap_or_default()));
            if s.stopping() {
                return Ok(());
            }
        }
        frm += hbs.len() as u64;
        if (hbs.len() as u64) < HEADER_BATCH {
            return Ok(());
        }
    }
    Ok(())
}

/// The ids of our chain at heights lo .. top-1 whose bodies the peer may lack. The bodies up to the
/// height it stated last are its own only if the tip it stated is a block of ours; if it is on
/// another branch, they start at the fork point `lo`.
fn bodies_to_push(n: &Arc<Node>, url: &str, lo: u64, top: u64) -> S<Vec<Id>> {
    let info = n.peers.with(url, |p| p.info.clone()).flatten();
    let (their_h, their_tip) = match info {
        Some((h, _, t)) => (h.parse::<u64>().ok(), wire::hexstr(&t, "tip", Some(32), None, 1).ok()),
        None => (None, None),
    };
    job(n, Class::Reads, move |c| {
        let mut start = lo;
        if let (Some(h), Some(t)) = (their_h, &their_tip) {
            if h >= lo && c.id_at(h)?.is_some_and(|i| i[..] == t[..]) {
                start = (h + 1).min(top);
            }
        }
        let mut out = Vec::new();
        for h in start..top {
            if let Some(i) = c.id_at(h)? {
                out.push(i);
            }
        }
        Ok(out)
    })
}

// ------------------------------------------------------------ bodies

/// Ask this peer for the bodies the core wants from it (`wanted`, `asked`): a run with `blocks`
/// when the peer's chain is the one wanted, else one by one.
fn bodies(n: &Arc<Node>, url: &str) -> S<()> {
    let s = n.sync.as_ref().unwrap();
    for _ in 0..4 {
        let peer = Some(url.to_string());
        let now = n.clock.now();
        let want: Vec<(u64, Id)> = job(n, Class::Blocks, move |c| {
            let mine: Vec<Id> = c
                .wanted(now)
                .into_iter()
                .filter(|(_, who)| who.contains(&peer))
                .map(|(b, _)| b)
                .take(128)
                .collect();
            let mut out = Vec::new();
            for bid in mine {
                if let Some(hb) = c.header(&bid)? {
                    out.push((u64::from_le_bytes(hb[2..10].try_into().unwrap()), bid));
                    c.asked(&peer, &bid, now);
                }
            }
            out.sort();
            Ok(out)
        })?;
        if want.is_empty() {
            return Ok(());
        }
        let wanted: Vec<Id> = want.iter().map(|(_, b)| *b).collect();
        let r = (|| -> S<()> {
            let got = run_blocks(n, url, want[0].0, &wanted)?;
            for (_, bid) in &want {
                if got.contains(bid) {
                    continue;
                }
                let out = call(
                    n,
                    url,
                    "GET",
                    &format!("/p2p/block?id={}", crate::hex(bid)),
                    None,
                    2 * (n.params.max_body_bytes as usize + HEADER_LEN) + 4096,
                    true,
                )?;
                if let Some(out) = out {
                    let v = out.get("block").cloned().unwrap_or(Value::Null);
                    offer_block_value(n, url, &v, true)?;
                }
                if s.stopping() {
                    return Ok(());
                }
            }
            Ok(())
        })();
        asks_over(n, url, wanted);
        r?;
    }
    Ok(())
}

/// 07 §5: the asks of this round are over. A body that is still missing is free to be asked of
/// another peer at once, and of this one after its wait.
fn asks_over(n: &Arc<Node>, url: &str, ids: Vec<Id>) {
    let peer = Some(url.to_string());
    let now = n.clock.now();
    let _ = job(n, Class::Blocks, move |c| {
        for bid in &ids {
            c.ask_failed(&peer, bid, now);
        }
        Ok(())
    });
}

/// Blocks in a run from `h0`. Returns the ids taken. A run whose first block is not one that was
/// wanted is not the chain that was wanted: nothing is taken from it.
fn run_blocks(n: &Arc<Node>, url: &str, h0: u64, wanted: &[Id]) -> S<Vec<Id>> {
    let mut spec = ListSpec::new("blocks", 4096);
    spec.item_min = HEADER_LEN;
    spec.item_max = Some(n.params.max_body_bytes as usize + HEADER_LEN);
    let target = format!("/p2p/blocks?from={h0}&bytes={BODY_RUN_BYTES}");
    let out = call_lists(n, url, "GET", &target, None, BLOCKS_ANSWER_MAX, true, &[spec])?;
    let Some(mut out) = out else { return Ok(Vec::new()) };
    let lst = hexlist_of(&mut out, "blocks", "a block that is not hex")?;
    let mut got: Vec<Id> = Vec::new();
    let mut last: Option<(bool, Vec<u8>)> = None;
    for b in lst {
        let bid = n.params.h("block", &b[..HEADER_LEN]);
        if !wanted.contains(&bid) && got.is_empty() {
            break;
        }
        let res = offer_block(n, url, &b, false)?;
        got.push(bid);
        last = Some((res.relay, b));
    }
    // catching up: of a run only its last block can be news, and only if it is our tip now
    if let Some((true, b)) = last {
        let ip = peer_ip(n, url);
        n.peers.post_news("block", &b, ip.as_deref(), Some(url));
    }
    Ok(got)
}

fn offer_block_value(n: &Arc<Node>, url: &str, v: &Value, relay: bool) -> S<Res> {
    let maxlen = n.params.max_body_bytes as usize + HEADER_LEN;
    let b = wire::hexbytes(v, "block", None, Some(maxlen), HEADER_LEN).map_err(|_| bad_answer("a block that is not hex"))?;
    offer_block(n, url, &b, relay)
}

fn offer_block(n: &Arc<Node>, url: &str, b: &[u8], relay: bool) -> S<Res> {
    let now = n.clock.now();
    let peer = Some(url.to_string());
    let b2 = b.to_vec();
    let res = job(n, Class::Blocks, move |c| c.offer_block(&peer, &b2, now))?;
    if res.status == "accepted" {
        gave(n, url, 0, 1);
    }
    after_peer(n, url, &res, "block", b, relay);
    Ok(res)
}

// ------------------------------------------------------------ the waiting list

fn waiting(n: &Arc<Node>, url: &str) -> S<()> {
    let s = n.sync.as_ref().unwrap();
    let mut spec = ListSpec::new("txs", n.lim.waiting_max);
    spec.exact = Some(32);
    let mut out = get_lists(n, url, "/p2p/waiting", LISTING_MAX, &[spec])?;
    let theirs = hexlist_of(&mut out, "txs", "waiting")?;
    let out = out.obj;
    let snap = out.get("snapshot").cloned().unwrap_or(Value::Null);
    let view = n.view();
    let theirs: Vec<Id> = theirs.into_iter().map(|t| t.try_into().unwrap()).collect();
    let have: std::collections::HashSet<Id> = view.ids.iter().copied().collect();
    let missing: Vec<Id> = theirs.iter().filter(|t| !have.contains(*t)).copied().collect();
    // what we hold and the peer lacks is pushed to it, once for each peer (a node behind a router
    // cannot be asked; a list that came back after a reorganisation was never news)
    let theirs_set: std::collections::HashSet<Id> = theirs.iter().copied().collect();
    let mut to_push = Vec::new();
    {
        let mut pushed_all = s.pushed.lock().unwrap();
        if pushed_all.len() >= MAP_MAX && !pushed_all.contains_key(url) {
            if let Some(old) = pushed_all.keys().next().cloned() {
                pushed_all.remove(&old);
            }
        }
        let pushed = pushed_all.entry(url.to_string()).or_default();
        for tid in &view.ids {
            if pushed.len() > 8192 {
                pushed.shift_remove_index(0);
            }
            if theirs_set.contains(tid) || pushed.contains_key(tid) {
                continue;
            }
            pushed.insert(*tid, ());
            to_push.push(*tid);
            if pushed.len().is_multiple_of(64) {
                break;
            }
        }
    }
    for tid in to_push {
        let raw = n.waiting_tx(tid).map_err(|_| Stop::Skip)?;
        if let Some(raw) = raw {
            post(n, url, "/p2p/tx", json!({"tx": crate::hex(&raw)}), 8192)?;
        }
    }
    for tid in missing.iter().take(64) {
        let o = call(n, url, "GET", &format!("/p2p/tx?id={}", crate::hex(tid)), None, 2 * n.lim.body_entry, true)?;
        let Some(o) = o else { continue };
        let raw = wire::hexbytes(o.get("tx").unwrap_or(&Value::Null), "tx", None, Some(n.lim.body_entry / 2), 1)
            .map_err(|_| bad_answer("tx"))?;
        let now = n.clock.now();
        let peer = Some(url.to_string());
        let r2 = raw.clone();
        let res = job(n, Class::Entries, move |c| c.offer_tx(&peer, &r2, now))?;
        after_peer(n, url, &res, "tx", &raw, true);
    }
    if !snap.is_null() {
        let sid = wire::id32(&snap, "snapshot").map_err(|_| bad_answer("snapshot"))?;
        if view.snapshot != Some(sid) {
            let o = call(n, url, "GET", "/p2p/snapshot", None, 2 * n.lim.body_entry, true)?;
            if let Some(o) = o {
                if let Some(v) = o.get("snapshot").filter(|v| !v.is_null()) {
                    let raw = wire::hexbytes(v, "snapshot", None, Some(n.lim.body_entry / 2), 1)
                        .map_err(|_| bad_answer("snapshot"))?;
                    let now = n.clock.now();
                    let peer = Some(url.to_string());
                    let r2 = raw.clone();
                    let res = job(n, Class::Entries, move |c| c.offer_snapshot(&peer, &r2, now))?;
                    after_peer(n, url, &res, "snapshot", &raw, true);
                }
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------ news

fn push(n: &Arc<Node>, url: &str) -> S<()> {
    let mut behind = false;
    let items = n.peers.take_news(url, 16);
    log::debug(&format!("push task for {} with {} items", log::esc(url, 200), items.len()));
    for it in items {
        let out = post(n, url, &format!("/p2p/{}", it.kind), json!({it.kind: crate::hex(&it.payload)}), 8192)?;
        let st = out.get("status").and_then(Value::as_str).unwrap_or("");
        log::debug(&format!("pushed {} to {}: {}", it.kind, log::esc(url, 200), log::esc(st, 50)));
        if it.kind == "block" && st == "unknown_parent" {
            behind = true;
        }
    }
    let ip = peer_ip(n, url);
    if !n.peers.ok(url, ip.as_deref()) {
        // another asked peer is at this address: one is enough
        gone(n, url);
        return Ok(());
    }
    if behind {
        push_behind(n, url)?;
    }
    Ok(())
}
