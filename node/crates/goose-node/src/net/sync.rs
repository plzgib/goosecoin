//! Catching up and news (brief: "Peers and sync"; INTERFACE §2; net/sync.py).
//!
//! One coordinator thread and PEERS_OUT fetcher threads, a fixed number, never one for each peer or
//! request. A peer has at most one task at a time. Everything a peer says goes through the core's
//! offers: sync decides nothing about validity and trusts no `height`, `work` or `ready` a peer
//! states. They only decide whom to ask.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use serde_json::{json, Map, Value};

use goose_rules::codec::HEADER_LEN;

use crate::{Id, Res};

use super::client::{fetch_lists, PeerError};
use super::guard::log;
use super::jobs::{Class, JobErr};
use super::json::{ListSpec, Parsed};
use super::limits::NetLimits;
use super::node::{Node, BEHIND_BLOCKS};
use super::wire;

const HEADER_BATCH: u64 = 3000;
/// Rounds of `locate` inside one gap (each makes it about 64 times smaller; four cover any chain)
const LOCATE_ROUNDS: usize = 4;
const BODY_RUN_BYTES: usize = 4_000_000;
const INFO_MAX: usize = 8192;
const LISTING_MAX: usize = 6008 * 70 + 4096;
const HEADERS_ANSWER_MAX: usize = HEADER_BATCH as usize * 392 + 4096;
const BLOCKS_ANSWER_MAX: usize = 2 * BODY_RUN_BYTES + 65536;

/// Why a task ends early.
enum Stop {
    /// the peer failed (a kind of PeerError)
    Peer(PeerError),
    /// the core was busy or too slow for this step, or our own chain moved under it; try later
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
    /// cumulative time paused for header checking since the last reset, capped at `claim_checking_seconds`
    checking_seconds: f64,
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

/// A node with `--advertise` asks each asked peer to list it this often (issue 96) ...
const ANNOUNCE_EVERY: f64 = 1800.0;
/// ... a peer that does not know the call (a 1.0.0 node: 404) once a day, and one that was full, refused or did not
/// answer again in 10 minutes.
const ANNOUNCE_UNKNOWN_WAIT: f64 = 24.0 * 3600.0;
const ANNOUNCE_RETRY: f64 = 600.0;
/// A peer that took the address, is still to check it, or knows it without handing it out is asked again soon
/// (`NetLimits::announce_soon`) this many times in a row; after that at the usual wait (a node that keeps failing its
/// check: every ANNOUNCE_RETRY).
const ANNOUNCE_SOON_ROUNDS: u32 = 3;
/// At most one check of an address that asked to be listed in this many seconds.
const CHECK_EVERY: f64 = 2.0;
/// The header a listed address must show is at least this far below both tips (a fork near the tip is no lie) ...
const CHECK_DEPTH: u64 = 12;
/// ... and it must state a height at most this far below this node's tip: a node still catching up asks again
/// later, and a copy that states height 0 cannot get by with the public first header.
const CHECK_LAG: u64 = 100;

/// The most urls each of the per-peer maps holds.
const MAP_MAX: usize = 64;
/// The most buckets the pace map holds.
const PACE_MAX: usize = 1024;

pub struct Sync {
    lim: NetLimits,
    stop: AtomicBool,
    wake_flag: Mutex<bool>,
    wake_cv: Condvar,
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

    /// Resets the claim-hold budget after a peer backs its claim with `BEHIND_BLOCKS` of valid
    /// headers or blocks in one poll. Keeps `at` monotonic so an out-of-order sample cannot rewind
    /// the accounting clock.
    fn reset_held(&self, mono: f64) {
        let mut h = self.held.lock().unwrap();
        h.seconds = 0.0;
        h.checking_seconds = 0.0;
        h.at = h.at.max(mono);
    }

    /// Counts the time since the last call if a peer states a chain well ahead (`ahead`). Time spent
    /// checking offered headers is paused up to `claim_checking_seconds` in all since the last reset (this
    /// node's own work, capped so slow or invalid header offers cannot freeze the budget forever). Each sampled
    /// interval is clamped to at most a second (a computer that slept), with a monotonic timestamp so
    /// out-of-order samples cannot rewind the clock. Returns true when the time has just run out.
    fn count_held(&self, mono: f64, ahead: bool) -> bool {
        let mut h = self.held.lock().unwrap();
        let dt = (mono - h.at).clamp(0.0, 1.0);
        h.at = h.at.max(mono);
        if !ahead || h.seconds > self.lim.claim_seconds {
            return false;
        }
        let checking_limit = self.lim.claim_checking_seconds;
        if self.checking.load(Ordering::SeqCst) > 0 && h.checking_seconds < checking_limit {
            let pause = (checking_limit - h.checking_seconds).min(dt);
            h.checking_seconds += pause;
            let rest = dt - pause;
            if rest <= 0.0 {
                return false;
            }
            h.seconds += rest;
            return h.seconds > self.lim.claim_seconds;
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
        // asking to be listed and checking those who ask (public nodes only): a thread of its own, so it never
        // holds up a poll
        if node.public {
            let n = node.clone();
            th.push(std::thread::Builder::new().name("sync-listing".into()).spawn(move || listing(&n)).unwrap());
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake();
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

// ------------------------------------------------------------ being listed (issue 96)

/// One step a second at most: check one address that asked to be listed (a public node that learns peers),
/// and ask one asked peer that answered to list this node (`--advertise`).
fn listing(n: &Arc<Node>) {
    let s = n.sync.as_ref().unwrap();
    let mut told: HashMap<String, f64> = HashMap::new();
    let mut soon: HashMap<String, u32> = HashMap::new();
    let mut last_check = f64::MIN;
    let mut summary = String::new();
    while !s.stopping() {
        for _ in 0..10 {
            if s.stopping() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let now = n.peers.mono();
        if n.public && n.discovery && now - last_check >= CHECK_EVERY {
            if let Some(u) = n.peers.take_check() {
                last_check = now;
                check(n, &u);
            }
        }
        let Some(me) = n.advertise.get() else { continue };
        if told.len() > MAP_MAX {
            told.retain(|_, t| *t > now);
            n.listed_by.lock().unwrap().retain(|u, _| told.contains_key(u));
            soon.retain(|u, _| told.contains_key(u));
        }
        let due = n.peers.active_urls().into_iter().find(|u| {
            told.get(u).is_none_or(|t| now >= *t) && n.peers.with(u, |p| p.last_ok.is_some()).unwrap_or(false)
        });
        if let Some(u) = due {
            let r = call(n, &u, "POST", "/p2p/peers", Some(json!({"url": me})), 4096, true);
            let status = match &r {
                Ok(Some(o)) => o.get("status").and_then(Value::as_str).unwrap_or("?").to_string(),
                // a seed's web proxy that answers 5xx while the seed restarts is asked again soon, not in a day
                Err(Stop::Peer(PeerError { kind: "status", detail, .. })) if detail.starts_with("answer 5") => "no answer".to_string(),
                Ok(None) | Err(Stop::Peer(PeerError { kind: "status", .. })) => "unknown call".to_string(),
                Err(_) => "no answer".to_string(),
            };
            // "known" too: a peer that learned this node from another one before it asked may not have reached it yet
            let quick = matches!(status.as_str(), "accepted" | "waiting" | "known");
            let rounds = if quick {
                let k = soon.entry(u.clone()).or_insert(0);
                *k += 1;
                *k
            } else {
                soon.remove(&u);
                0
            };
            let wait = match status.as_str() {
                _ if quick && rounds <= ANNOUNCE_SOON_ROUNDS => n.lim.announce_soon,
                "listed" | "known" => ANNOUNCE_EVERY,
                "unknown call" => ANNOUNCE_UNKNOWN_WAIT,
                _ => ANNOUNCE_RETRY,
            };
            let old = n.listed_by.lock().unwrap().insert(u.clone(), status.clone());
            if old.as_deref() != Some(status.as_str()) {
                log::info(&format!("asked peer {} to list this node: {}", log::esc(&u, 200), log::esc(&status, 40)));
            }
            told.insert(u, now + wait);
            let st = n.listing_status(me);
            let (asked, listed) = (st["asked"].as_u64().unwrap_or(0), st["listed"].as_u64().unwrap_or(0));
            let line = if listed > 0 {
                format!("this node is public and checked: listed by {listed} of {asked} asked peers")
            } else {
                format!("this node is not listed yet by any of {asked} asked peers")
            };
            if line != summary {
                log::info(&line);
                summary = line;
            }
        }
    }
}

/// Checks an address that asked to be listed, more closely than a poll does: its `/p2p/info` must be on this
/// chain and not this node, state a height near this node's tip, and give the header this node holds at a
/// random height well below both tips, so a copied `/p2p/info` answer proves nothing (a relay that passes every
/// request on to a real node does pass: it serves the chain as well as that node does). On a young chain (a tip
/// below CHECK_DEPTH) the header is the first one, which anyone has. Only then is it asked and handed out to others. A
/// failed check forgets the address and nothing more: no points, no ban, nothing written to `removed`.
fn check(n: &Arc<Node>, url: &str) {
    let passed = (|| -> S<bool> {
        let info = get(n, url, "/p2p/info", INFO_MAX)?;
        let g = |k: &str| info.get(k).cloned().unwrap_or(Value::Null);
        let chain = wire::hexbytes(&g("chain_id"), "chain_id", Some(32), None, 1).map_err(|_| bad_answer("info"))?;
        let height = wire::decimal(&g("height"), "height", 20, None).map_err(|_| bad_answer("info"))?;
        if chain[..] != n.params.chain_id()[..] || g("proto").as_u64() != Some(1) {
            return Ok(false);
        }
        if info.get("nonce").and_then(Value::as_str).is_some_and(|x| n.peers.own_nonce(x)) {
            n.peers.mark_self(url);
            return Ok(false);
        }
        let tip = n.tip().height;
        if height.saturating_add(CHECK_LAG) < tip {
            return Ok(false);
        }
        let g0 = n.params.genesis_height;
        let top = tip.min(height).saturating_sub(CHECK_DEPTH).max(g0);
        let h = g0 + ((n.peers.random() * (top - g0 + 1) as f64) as u64).min(top - g0);
        let ours = job(n, Class::Reads, move |c| c.headers_from(h, 1))?;
        let mut spec = ListSpec::new("headers", 1);
        spec.exact = Some(HEADER_LEN);
        let mut out = get_lists(n, url, &format!("/p2p/headers?from={h}&count=1"), 4096, &[spec])?;
        let theirs = hexlist_of(&mut out, "headers", "a header that is not hex")?;
        Ok(!ours.is_empty() && theirs.first() == ours.first())
    })();
    if matches!(passed, Err(Stop::Skip) | Err(Stop::Peer(PeerError { kind: "busy", .. }))) {
        n.peers.check_later(url); // this node's core, or the peer, was busy: to the back of the queue
    } else if matches!(passed, Ok(true)) && n.peers.vouch(url) {
        log::info(&format!("peer {} asked to be listed and passed the check", log::esc(url, 200)));
    } else if n.peers.with(url, |p| p.busy).unwrap_or(false) {
        n.peers.check_failed(url);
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
    let g = |k: &str| info.get(k).cloned().unwrap_or(Value::Null);
    let parsed = (|| -> wire::W<_> {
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
        Ok((chain, proto, height, work, tip_id, their_time, versions))
    })();
    let Ok((chain, proto, height, work, tip_id, their_time, versions)) = parsed else {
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
    if info.get("nonce").and_then(Value::as_str).is_some_and(|x| n.peers.own_nonce(x)) {
        // this node itself, under an address someone gossiped or the operator gave
        log::info(&format!("peer {} is this node itself and is not asked again", log::esc(url, 200)));
        n.peers.mark_self(url);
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
    if n.discovery && n.peers.random() < 0.25 {
        learn(n, url)?;
    }
    n.peers.schedule(url);
    Ok(())
}

/// The peer gave new headers or new blocks. BEHIND_BLOCKS of either in one poll back what it states: a peer
/// that only passes on the block just found elsewhere must not be able to hold the node back with it. A peer
/// with real proof of work (BEHIND_BLOCKS of valid headers or blocks in one poll) can reset the claim budget;
/// that is expected because showing that much valid work is costly.
fn gave(n: &Arc<Node>, url: &str, headers: u64, blocks: u64) {
    let backed = n.peers.with(url, |p| {
        p.last_ok = Some(n.peers.mono());
        p.gave.0 += headers;
        p.gave.1 += blocks;
        let backed = p.gave.0.max(p.gave.1) >= BEHIND_BLOCKS;
        if backed {
            p.unbacked = 0;
        }
        backed
    });
    if let (Some(true), Some(s)) = (backed, &n.sync) {
        s.reset_held(n.clock.mono());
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

/// Ask the peer where our chain and its chain part. Returns the height of the first block after the fork.
///
/// The answer is the highest offered block the peer holds, so the part lies between it and the next offered
/// block above it. Offered blocks thin out going down (1, 2, 4, ... apart), so after a deep fork that gap is
/// wide, and a first page of headers from its low end can be all, or nearly all, blocks both hold: it then has
/// no more work than the other side's tip and is dropped, at every poll. So blocks spread through the gap are
/// offered again until the two are neighbours (each round makes the gap about 64 times smaller). Found by
/// SidGrip (community PRs #74 and #188).
fn locate(n: &Arc<Node>, url: &str) -> S<u64> {
    let pairs = locate_ids(n)?;
    let first = pairs.last().copied();
    let mut at = ask_locate(n, url, &pairs, None)?;
    let mut hi = pairs.iter().map(|p| p.0).filter(|&h| h > at.0).min();
    for _ in 0..LOCATE_ROUNDS {
        let Some(top) = hi.filter(|&t| t - at.0 > 1) else { break };
        let pairs = gap_ids(n, at.0, top)?;
        if !pairs.contains(&at) {
            // our own chain moved under us: an honest peer may hold none of these, so the next poll locates again
            return Err(Stop::Skip);
        }
        let low = at.0;
        at = ask_locate(n, url, &pairs, first)?;
        if at.0 < low {
            // the peer's chain moved. No points, but `busy` and not Skip: a peer that says so at every poll and
            // shows nothing must not hold the node back (`unbacked`)
            return Err(PeerError::new("busy", "its chain changed during locate").into());
        }
        hi = Some(pairs.iter().map(|p| p.0).filter(|&h| h > at.0).min().unwrap_or(top));
    }
    Ok(at.0 + 1)
}

/// Headers asked for in one page: HEADER_BATCH, or fewer where this node's limits say so (tests).
fn page(n: &Arc<Node>) -> u64 {
    (n.lim.headers_max as u64).clamp(1, HEADER_BATCH)
}

/// Blocks of our chain spread evenly between heights `lo` and `hi` (both left out), highest first, then `lo`
/// itself, so that the answer is never below `lo`.
fn gap_ids(n: &Arc<Node>, lo: u64, hi: u64) -> S<Vec<(u64, Id)>> {
    let k = n.lim.locate_ids_max.saturating_sub(1).max(1) as u64;
    let step = (hi - lo).div_ceil(k + 1).max(1);
    let mut hs: Vec<u64> = (1..=k).map(|i| lo + i * step).filter(|&h| h < hi).collect();
    hs.reverse();
    hs.push(lo);
    let hs2 = hs.clone();
    let got = job(n, Class::Reads, move |c| hs2.iter().map(|&x| c.id_at(x)).collect::<Result<Vec<_>, _>>())?;
    Ok(hs.into_iter().zip(got).filter_map(|(x, i)| i.map(|i| (x, i))).collect())
}

/// One `locate` call: the height and id of the answer, which must be one of the blocks offered, or `first`, the
/// first block of the chain: a peer that holds none of them answers with that.
fn ask_locate(n: &Arc<Node>, url: &str, pairs: &[(u64, Id)], first: Option<(u64, Id)>) -> S<(u64, Id)> {
    let ids: Vec<String> = pairs.iter().map(|(_, i)| crate::hex(i)).collect();
    let out = post(n, url, "/p2p/locate", json!({"ids": ids}), INFO_MAX)?;
    let g = |k: &str| out.get(k).cloned().unwrap_or(Value::Null);
    let lid = wire::hexbytes(&g("id"), "id", Some(32), None, 1).map_err(|_| bad_answer("locate"))?;
    let lh = wire::decimal(&g("height"), "height", 20, None).map_err(|_| bad_answer("locate"))?;
    let offered = pairs.iter().copied().chain(first).find(|(h, i)| *h == lh && i[..] == lid[..]);
    offered.ok_or_else(|| bad_answer("locate answers with a block that was not offered"))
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
    let batch = page(n);
    let mut frm = locate(n, url)?;
    let mut refetched = false;
    // a page of this call already backed the peer's claim (new headers, or bodies still to come)
    let mut backed = false;
    while !s.stopping() && n.clock.mono() < deadline {
        let mut spec = ListSpec::new("headers", batch as usize);
        spec.exact = Some(HEADER_LEN);
        let mut out = get_lists(n, url, &format!("/p2p/headers?from={frm}&count={batch}"), HEADERS_ANSWER_MAX, &[spec])?;
        let hbs = hexlist_of(&mut out, "headers", "a header that is not hex")?;
        if hbs.is_empty() {
            // a peer that states more work than ours and has no headers to show for it: points, and
            // it is asked less often (a named peer is never dropped for it, INTERFACE §2). Not after a
            // full page this call took: its branch simply ended at a page's end.
            if !backed {
                n.peers.with(url, |p| p.empty += 1);
                penalise(n, url, 20);
            }
            return Ok(());
        }
        let now = n.clock.now();
        let peer = Some(url.to_string());
        let checking = Checking::new(&s.checking);
        let r = n.offer_headers(&peer, hbs.clone(), now, 30.0, None, &|| {
            // This poll is still checking the peer's answer, so keep its claim fresh between jobs.
            n.peers.with(url, |p| p.last_ok = Some(n.peers.mono()));
            s.stopping()
        });
        drop(checking);
        let res = match r {
            Ok(r) => r,
            Err(_) => return Err(Stop::Skip),
        };
        after_peer(n, url, &res, "headers", &[], true);
        // Issue 209: a peer's stated work holds this node back (`in_step`) only while the peer backs it. New
        // headers back it. Headers the node already holds back it only while bodies are still to come.
        if res.status == "accepted" {
            backed = true;
            n.peers.with(url, |p| p.empty = 0);
            gave(n, url, res.fresh as u64, 0);
        } else if res.status == "known" {
            // bodies are still to come for headers THIS peer gave: the work it states is real, not a claim
            let (params, batch, who) = (n.params.clone(), hbs.clone(), peer.clone());
            let pending = job(n, Class::Reads, move |c| {
                Ok(batch.iter().any(|h| {
                    c.missing.get(&goose_rules::codec::block_id(&params, h)).is_some_and(|m| m.from.contains_key(&who))
                }))
            })?;
            if !pending {
                if !backed {
                    n.peers.with(url, |p| p.empty += 1);
                }
                return Ok(());
            }
            backed = true;
            n.peers.with(url, |p| p.empty = 0);
        }
        if !matches!(res.status, "accepted" | "known") {
            // `dropped`: what of the branch is in this batch has no more work than the tip. If the
            // batch was full and began with headers the node holds, the branch starts later: ask once
            // more from the first new header, so that the sequence is the branch's first page.
            let known = leading_known(&res);
            if res.status == "dropped" && hbs.len() as u64 == batch && known > 0 && !refetched {
                refetched = true;
                frm += known;
                continue;
            }
            // headers that carry no more work than the tip back no claim of more
            if !backed {
                n.peers.with(url, |p| p.empty += 1);
            }
            return Ok(());
        }
        bodies(n, url)?;
        frm += hbs.len() as u64;
        if (hbs.len() as u64) < batch {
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
    let batch = page(n);
    let mut frm = locate(n, url)?;
    log::debug(&format!("peer {} is behind: sending headers from height {frm}", log::esc(url, 200)));
    while !s.stopping() && n.clock.mono() < deadline {
        let f2 = frm;
        let hbs = job(n, Class::Reads, move |c| c.headers_from(f2, batch))?;
        if hbs.is_empty() {
            return Ok(());
        }
        let hx: Vec<String> = hbs.iter().map(|h| crate::hex(h)).collect();
        let out = post(n, url, "/p2p/headers", json!({"headers": hx}), 2 * batch as usize * 70 + 4096)?;
        let want = match out.get("want") {
            None => Vec::new(),
            Some(Value::Array(a)) if a.len() <= batch as usize => a.clone(),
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
            n.heard();
            log::debug(&format!("block to {}: {}", log::esc(url, 200), o.get("status").map(|v| v.to_string()).unwrap_or_default()));
            if s.stopping() {
                return Ok(());
            }
        }
        frm += hbs.len() as u64;
        if (hbs.len() as u64) < batch {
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
/// when the peer's chain is the one wanted, else one by one. The run starts at the first body the
/// core named when that body is on the branch with the most work, else at the lowest height asked.
/// A peer on another branch gives nothing for that start; the run is then asked once more from the
/// lowest height.
fn bodies(n: &Arc<Node>, url: &str) -> S<()> {
    let s = n.sync.as_ref().unwrap();
    for _ in 0..4 {
        let peer = Some(url.to_string());
        let now = n.clock.now();
        let (start, lowest, want): (u64, u64, Vec<(u64, Id)>) = job(n, Class::Blocks, move |c| {
            let mine: Vec<Id> = c.wanted_for(&peer, now).into_iter().take(128).collect();
            let mut out = Vec::new();
            for bid in mine {
                if let Some(hb) = c.header(&bid)? {
                    out.push((u64::from_le_bytes(hb[2..10].try_into().unwrap()), bid));
                    c.asked(&peer, &bid, now);
                }
            }
            // the first body is on the branch with the most work only while that branch has one for this peer
            let lowest = out.iter().map(|(h, _)| *h).min().unwrap_or(0);
            let start = match out.first() {
                Some((h, bid)) if c.is_ahead(bid) => *h,
                _ => lowest,
            };
            out.sort();
            Ok((start, lowest, out))
        })?;
        if want.is_empty() {
            return Ok(());
        }
        let wanted: Vec<Id> = want.iter().map(|(_, b)| *b).collect();
        let r = (|| -> S<()> {
            let mut got = run_blocks(n, url, start, &wanted)?;
            if got.is_empty() && lowest != start {
                got = run_blocks(n, url, lowest, &wanted)?;
            }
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

/// The next of `ids` to push to a peer, at most 64: none it lists (`theirs`) and none of the last 8,192 it was
/// sent (`pushed`), to which they are added.
fn next_to_push(pushed: &mut IndexMap<Id, ()>, ids: &[Id], theirs: &std::collections::HashSet<Id>) -> Vec<Id> {
    let mut out = Vec::new();
    for tid in ids {
        if pushed.len() > 8192 {
            pushed.shift_remove_index(0);
        }
        if theirs.contains(tid) || pushed.contains_key(tid) {
            continue;
        }
        pushed.insert(*tid, ());
        out.push(*tid);
        if out.len() == 64 {
            break;
        }
    }
    out
}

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
    let to_push = {
        let mut pushed_all = s.pushed.lock().unwrap();
        if pushed_all.len() >= MAP_MAX && !pushed_all.contains_key(url) {
            if let Some(old) = pushed_all.keys().next().cloned() {
                pushed_all.remove(&old);
            }
        }
        next_to_push(pushed_all.entry(url.to_string()).or_default(), &view.ids, &theirs_set)
    };
    let mut push_err = None;
    for (i, tid) in to_push.iter().enumerate() {
        let sent = (|| -> S<()> {
            if let Some(raw) = n.waiting_tx(*tid).map_err(|_| Stop::Skip)? {
                post(n, url, "/p2p/tx", json!({"tx": crate::hex(&raw)}), 8192)?;
            }
            Ok(())
        })();
        if let Err(e) = sent {
            // One the peer firmly refused (a 4xx other than 429; a 5xx or a failure to reach it is not a
            // no) stays marked; any other is tried again on the next poll. A peer that answered this one
            // still gets the rest, so one payment cannot hold them up; at a busy peer or one out of reach
            // posting stops here. What the peer lists is still fetched below, so a peer that keeps
            // refusing posts does not cut this node off from its waiting list.
            let firm = matches!(&e, Stop::Peer(PeerError { kind: "status", detail, .. }) if detail.starts_with("answer 4"));
            let answered = matches!(&e, Stop::Peer(PeerError { kind: "status" | "bad_answer", .. }));
            let end = if answered { i + 1 } else { to_push.len() };
            let mut pushed_all = s.pushed.lock().unwrap();
            if let Some(pushed) = pushed_all.get_mut(url) {
                for t in &to_push[i + usize::from(firm)..end] {
                    pushed.shift_remove(t);
                }
            }
            push_err = Some(e);
            if !answered {
                break;
            }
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
    push_err.map_or(Ok(()), Err)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_pushes_at_most_64_however_many_went_before() {
        let id = |k: usize| goose_rules::hash::sha3(&k.to_le_bytes());
        let ids: Vec<Id> = (0..200).map(id).collect();
        for before in [0, 10, 8191, 8192, 8193] {
            let mut pushed: IndexMap<Id, ()> = (1000..1000 + before).map(|k| (id(k), ())).collect();
            let theirs = ids[..3].iter().copied().collect();
            assert_eq!(next_to_push(&mut pushed, &ids, &theirs), ids[3..67], "{before} went before");
            assert_eq!(next_to_push(&mut pushed, &ids, &theirs), ids[67..131], "the next round goes on from there");
            assert!(pushed.len() <= 8193);
        }
    }

    #[test]
    fn checking_pause_uses_its_own_cap_and_resets_when_backed() {
        let lim = NetLimits { claim_seconds: 1.0, claim_checking_seconds: 2.0, ..NetLimits::default() };
        let s = Sync::new(&lim);
        assert!(!s.count_held(10.0, false));
        s.checking.store(1, Ordering::SeqCst);

        // First 2.0s while checking are paused and do not charge `seconds`.
        assert!(!s.count_held(11.0, true));
        assert!(!s.count_held(11.8, true));
        assert_eq!(s.held.lock().unwrap().seconds, 0.0);

        // Boundary call splits 0.2s into checking pause and spills 0.8s into `seconds`.
        assert!(!s.count_held(12.8, true));
        assert!((s.held.lock().unwrap().checking_seconds - 2.0).abs() < 1e-9);
        assert!((s.held.lock().unwrap().seconds - 0.8).abs() < 1e-9);

        // Remaining checking calls keep charging until the budget is spent (> 1.0s).
        // Exact equality (seconds == claim_seconds) stays unspent until a further positive tick.
        assert!(!s.count_held(13.0, true));
        assert!(!s.claims_spent());
        assert!(s.count_held(13.1, true));
        assert!(s.claims_spent());

        // Backing work resets both `seconds` and `checking_seconds`; checking on/off/on accumulates cumulatively.
        s.reset_held(15.0);
        assert!(!s.claims_spent());
        assert_eq!(s.held.lock().unwrap().checking_seconds, 0.0);
        assert!(!s.count_held(16.0, true));
        assert_eq!(s.held.lock().unwrap().seconds, 0.0);
        assert!((s.held.lock().unwrap().checking_seconds - 1.0).abs() < 1e-9);
        s.checking.store(0, Ordering::SeqCst);
        assert!(!s.count_held(16.5, true));
        assert!((s.held.lock().unwrap().seconds - 0.5).abs() < 1e-9);
        s.checking.store(1, Ordering::SeqCst);
        assert!(!s.count_held(17.5, true));
        assert!((s.held.lock().unwrap().checking_seconds - 2.0).abs() < 1e-9);
        assert!((s.held.lock().unwrap().seconds - 0.5).abs() < 1e-9);
    }

    #[test]
    fn slow_header_checking_can_finish_a_page_but_cannot_pause_claims_forever() {
        let lim = NetLimits::default();
        let s = Sync::new(&lim);
        let _checking = Checking::new(&s.checking);
        let page_seconds = HEADER_BATCH / 5;

        for second in 1..=page_seconds {
            assert!(!s.count_held(second as f64, true));
        }
        assert!(!s.claims_spent());
        {
            let h = s.held.lock().unwrap();
            assert_eq!(h.checking_seconds, page_seconds as f64);
            assert_eq!(h.seconds, 0.0);
        }

        // If checking continues, the claim budget is charged for every further second.
        for second in 1..=lim.claim_seconds as u64 {
            assert!(!s.count_held((page_seconds + second) as f64, true));
        }
        assert!(!s.claims_spent());
        assert!(s.count_held(lim.claim_checking_seconds + lim.claim_seconds + 0.5, true));
        assert!(s.claims_spent());
    }

    #[test]
    fn slow_download_spends_claims_without_using_the_checking_pause() {
        let lim = NetLimits::default();
        let s = Sync::new(&lim);
        for second in 1..=lim.claim_seconds as u64 {
            assert!(!s.count_held(second as f64, true));
        }
        assert!(!s.claims_spent());
        assert!(s.count_held(lim.claim_seconds + 0.5, true));
        assert!(s.claims_spent());
        assert_eq!(s.held.lock().unwrap().checking_seconds, 0.0);
    }

    #[test]
    fn out_of_order_timestamps_never_rewind_claim_clock() {
        // Fresh Held::default() clamps even a large first positive sample to at most 1.0s.
        let lim = NetLimits { claim_seconds: 1.5, ..NetLimits::default() };
        let fresh = Sync::new(&lim);
        assert!(!fresh.count_held(50.0, true));
        assert!((fresh.held.lock().unwrap().seconds - 1.0).abs() < 1e-9);

        let s = Sync::new(&lim);
        assert!(!s.count_held(10.0, false));
        assert!(!s.count_held(11.0, true));
        // An out-of-order older sample charges 0 and does not move `at` backward.
        assert!(!s.count_held(9.0, true));
        assert!((s.held.lock().unwrap().seconds - 1.0).abs() < 1e-9);
        assert!(!s.count_held(11.2, true));
        assert!((s.held.lock().unwrap().seconds - 1.2).abs() < 1e-9);

        // Large jump clamps dt to 1.0s and spends the budget.
        assert!(s.count_held(100.0, true));
        assert!(s.claims_spent());

        // Delayed sample arriving right after reset_held(150.0) must not rewind `at` to 149.8.
        s.reset_held(150.0);
        assert!(!s.count_held(149.8, true));
        assert!(!s.count_held(150.2, true));
        assert!((s.held.lock().unwrap().seconds - 0.2).abs() < 1e-9);

        // Passing an older timestamp directly to reset_held also preserves the monotonic maximum.
        s.reset_held(140.0);
        assert!(!s.count_held(150.5, true));
        assert!((s.held.lock().unwrap().seconds - 0.3).abs() < 1e-9);
    }
}
