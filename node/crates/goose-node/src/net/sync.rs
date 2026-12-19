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
    /// header-only progress may reset `seconds` at most once until validated blocks arrive
    header_only_reset: bool,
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
/// that only passes on the block just found elsewhere must not be able to hold the node back with it.
/// Header-only progress resets the global held-claim clock at most once until validated blocks actually land,
/// so a peer that trickles valid headers while withholding their bodies cannot freeze block building forever.
fn gave(n: &Arc<Node>, url: &str, headers: u64, blocks: u64) {
    let backed = n.peers.with(url, |p| {
        p.gave.0 += headers;
        p.gave.1 += blocks;
        let blocks_backed = p.gave.1 >= BEHIND_BLOCKS;
        let headers_backed = p.gave.0 >= BEHIND_BLOCKS;
        if blocks_backed || headers_backed {
            p.unbacked = 0;
        }
        (blocks_backed, headers_backed)
    });
    if let (Some((blocks_backed, headers_backed)), Some(s)) = (backed, &n.sync) {
        if blocks_backed {
            let mut h = s.held.lock().unwrap();
            h.seconds = 0.0;
            h.header_only_reset = false;
        } else if headers_backed {
            let mut h = s.held.lock().unwrap();
            if !h.header_only_reset {
                h.seconds = 0.0;
                h.header_only_reset = true;
            }
        }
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
///
/// The answer is the highest offered block the peer holds, so the part lies between it and the next offered
/// block above it. Offered blocks thin out going down (1, 2, 4, ... apart), so after a fork more than a page
/// of headers deep that gap is wider than a page: the first page would be blocks both hold, and the peer's
/// branch would never be seen. So blocks spread through the gap are offered again until the gap fits in one
/// page (each round makes it about 64 times smaller). Found by SidGrip (community PR #74).
fn locate(n: &Arc<Node>, url: &str) -> S<u64> {
    let pairs = locate_ids(n)?;
    let mut lh = ask_locate(n, url, &pairs)?;
    let mut hi = pairs.iter().map(|p| p.0).filter(|&h| h > lh).min();
    for _ in 0..LOCATE_ROUNDS {
        let Some(top) = hi.filter(|&t| t - lh > page(n)) else { break };
        let pairs = gap_ids(n, lh, top)?;
        if !pairs.iter().any(|p| p.0 == lh) {
            break; // our own chain moved under us: the next poll locates again
        }
        let got = ask_locate(n, url, &pairs)?;
        hi = Some(pairs.iter().map(|p| p.0).filter(|&h| h > got).min().unwrap_or(top));
        lh = got;
    }
    Ok(lh + 1)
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

/// One `locate` call: the height of the answer, which must be one of the blocks offered.
fn ask_locate(n: &Arc<Node>, url: &str, pairs: &[(u64, Id)]) -> S<u64> {
    let ids: Vec<String> = pairs.iter().map(|(_, i)| crate::hex(i)).collect();
    let out = post(n, url, "/p2p/locate", json!({"ids": ids}), INFO_MAX)?;
    let g = |k: &str| out.get(k).cloned().unwrap_or(Value::Null);
    let lid = wire::hexbytes(&g("id"), "id", Some(32), None, 1).map_err(|_| bad_answer("locate"))?;
    let lh = wire::decimal(&g("height"), "height", 20, None).map_err(|_| bad_answer("locate"))?;
    if !pairs.iter().any(|(h, i)| *h == lh && i[..] == lid[..]) {
        return Err(bad_answer("locate answers with a block that was not offered"));
    }
    Ok(lh)
}

/// The list of this key of an answer, as bytes (its bounds were given when the answer was parsed).
fn hexlist_of(out: &mut Parsed, key: &str, what: &str) -> S<Vec<Vec<u8>>> {
    out.take(key).map_err(|_| bad_answer(what))
}

/// How many headers at the start of an offer the core already held.
fn leading_known(res: &Res) -> u64 {
    res.items.iter().take_while(|it| it.status == "known").count() as u64
}

/// True when `hbs` is a full page of contiguous linked headers starting at `frm`.
fn advancing_known_page(params: &goose_rules::params::Params, hbs: &[Vec<u8>], frm: u64, batch: u64) -> bool {
    if hbs.len() as u64 != batch {
        return false;
    }
    let mut prev_id: Option<Id> = None;
    for (idx, hb) in hbs.iter().enumerate() {
        let Ok(hdr) = goose_rules::codec::Header::decode(hb) else {
            return false;
        };
        if hdr.height != frm.saturating_add(idx as u64) {
            return false;
        }
        if let Some(pid) = prev_id {
            if hdr.prev != pid {
                return false;
            }
        }
        prev_id = Some(goose_rules::codec::block_id(params, hb));
    }
    true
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
    let mut known_skipped = 0u64;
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
            backed = true;
            n.peers.with(url, |p| p.empty = 0);
            gave(n, url, (hbs.len() as u64).saturating_sub(leading_known(&res)), 0);
        } else if res.status == "known" {
            // bodies are still to come for headers THIS peer gave: the work it states is real, not a claim
            let (params, batch_hs, who) = (n.params.clone(), hbs.clone(), peer.clone());
            let (pending, on_side_branch, max_side) = job(n, Class::Reads, move |c| {
                let pending = batch_hs.iter().any(|h| {
                    c.missing
                        .get(&goose_rules::codec::block_id(&params, h))
                        .is_some_and(|m| m.from.contains_key(&who))
                });
                let on_side = match batch_hs.last().and_then(|last| {
                    goose_rules::codec::Header::decode(last)
                        .ok()
                        .map(|hdr| (hdr.height, goose_rules::codec::block_id(&params, last)))
                }) {
                    Some((h, lid)) => c.id_at(h)? != Some(lid),
                    None => false,
                };
                Ok((pending, on_side, c.limits.side_blocks as u64))
            })?;
            if !pending {
                // A full contiguous known page off our active chain may belong to a previously stored
                // side branch whose new headers begin on a later page: keep paging across up to
                // `side_blocks` known headers without marking the peer as backed or resetting `empty`.
                // If the page lies on our own active chain, the peer lied to `locate`: stop immediately.
                if on_side_branch
                    && known_skipped < max_side
                    && advancing_known_page(&n.params, &hbs, frm, batch)
                {
                    known_skipped = known_skipped.saturating_add(hbs.len() as u64);
                    frm = frm.saturating_add(hbs.len() as u64);
                    continue;
                }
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
            if s.stopping() {
                return Ok(());
            }
            let blk = job(n, Class::Reads, move |c| c.block(&bid))?;
            let Some(blk) = blk else { continue };
            let o = post(n, url, "/p2p/block", json!({"block": crate::hex(&blk)}), 8192)?;
            n.heard();
            log::debug(&format!("block to {}: {}", log::esc(url, 200), o.get("status").map(|v| v.to_string()).unwrap_or_default()));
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
            let mine: Vec<Id> = c.wanted_for(&peer, now).into_iter().take(128).collect();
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
    let candidates: Vec<Id> = {
        let pushed_all = s.pushed.lock().unwrap();
        let pushed = pushed_all.get(url);
        view.ids
            .iter()
            .copied()
            .filter(|tid| !theirs_set.contains(tid) && !pushed.is_some_and(|p| p.contains_key(tid)))
            .collect()
    };
    let to_push: Vec<(Id, Vec<u8>)> = if candidates.is_empty() {
        Vec::new()
    } else {
        job(n, Class::Reads, move |c| {
            let mut sender_rank: HashMap<(u8, [u8; 32]), usize> = HashMap::new();
            let mut items: Vec<(usize, u64, usize, Id, Vec<u8>)> = Vec::new();
            for (idx, tid) in candidates.into_iter().enumerate() {
                let Some(raw) = c.waiting_tx(&tid) else { continue };
                let (rank, nonce) = match goose_rules::offer::decode_tx(&c.params, c.tip.height, &raw) {
                    Ok(goose_rules::codec::Tx::Send(tx)) => {
                        let r = *sender_rank.entry((0, tx.from)).or_insert(idx);
                        (r, tx.nonce)
                    }
                    Ok(goose_rules::codec::Tx::OracleSet(o)) => {
                        let r = *sender_rank.entry((1, [0u8; 32])).or_insert(idx);
                        (r, o.n)
                    }
                    Err(_) => (usize::MAX, 0),
                };
                items.push((rank, nonce, idx, tid, raw));
            }
            items.sort_by_key(|&(rank, nonce, idx, _, _)| (rank, nonce, idx));
            items.truncate(64);
            Ok(items.into_iter().map(|(_, _, _, tid, raw)| (tid, raw)).collect())
        })?
    };
    for (tid, raw) in to_push {
        let out = post(n, url, "/p2p/tx", json!({"tx": crate::hex(&raw)}), 8192)?;
        let st = out.get("status").and_then(Value::as_str);
        let code = out.get("code").and_then(Value::as_str);
        if matches!(st, Some("limited" | "busy")) || (st == Some("too_cheap") && code == Some("FULL")) {
            continue;
        }
        let mut pushed_all = s.pushed.lock().unwrap();
        if pushed_all.len() >= MAP_MAX && !pushed_all.contains_key(url) {
            if let Some(old) = pushed_all.keys().next().cloned() {
                pushed_all.remove(&old);
            }
        }
        let pushed = pushed_all.entry(url.to_string()).or_default();
        if pushed.len() >= 8192 {
            pushed.shift_remove_index(0);
        }
        pushed.insert(tid, ());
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
