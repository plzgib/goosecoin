//! The HTTP server: reads requests within bounds, routes, answers (INTERFACE §1, §6, §7).
//!
//! One thread for each connection, at most CONN_MAX of them and CONN_PER_ADDR from one address (behind
//! a named proxy: from one forwarded address). A connection that waits for the first byte of a request
//! is idle. A connection whose request is still arriving (head or body) can also be closed to make room,
//! the oldest idle or head first, then the slowest body; one being answered never is. When the table is
//! full a newcomer closes such a connection, the idle time shrinks as the table fills, and the last slots
//! are kept for addresses that hold none. If none can give way the accepting thread itself answers 503
//! and closes. A head or body that runs out of time costs the sender a few penalty points. Each stage has its own deadline (the head within
//! HEAD_SECONDS of its first byte, the body within BODY_SECONDS, the answer within WRITE_SECONDS, an
//! idle kept connection is closed after IDLE_SECONDS at most), enforced with socket timeouts
//! computed from what is left of the stage, so a client that sends one byte every few seconds is cut
//! off when the stage is over. No lock is held while a socket is read or written.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::guard::{log, Kind};
use super::node::Node;
use super::wire::{find_new, parse_query, Refused};

pub type Handler = fn(&Arc<Node>, &Request) -> Result<(u16, Value), Refused>;
pub type Check = fn(&Arc<Node>, &Request) -> Result<(), Refused>;

pub struct Route {
    pub method: &'static str,
    pub path: &'static str,
    pub handler: Handler,
    pub max_body: usize,
    pub check: Option<Check>,
}

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    /// the address the request is counted against (X-Forwarded-For of a named proxy, else the socket's)
    pub addr: String,
    pub sock_addr: String,
    pub port: u16,
    /// answer bytes the handler took from the budget before its work (`Budget::reserve`)
    pub held: std::cell::Cell<usize>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Content Too Large",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

/// `cors`: any web page may read the answer.
pub fn answer_bytes(status: u16, obj: &Value, keep: bool, cors: bool) -> Vec<u8> {
    let body = serde_json::to_vec(obj).unwrap_or_default();
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Length: {}\r\nConnection: {}\r\n",
        reason(status),
        body.len(),
        if keep { "keep-alive" } else { "close" }
    );
    if cors {
        head.push_str("Access-Control-Allow-Origin: *\r\n");
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend(body);
    out
}

pub fn error_obj(error: &str, detail: &str) -> Value {
    let d: String = detail.chars().take(200).collect();
    json!({"ok": false, "error": error, "detail": d})
}

/// A count of answer bytes in flight, all together and for one address.
pub struct Budget {
    total: usize,
    per_addr: usize,
    used: Mutex<(usize, HashMap<String, usize>)>,
}

impl Budget {
    /// Takes `n` bytes for the answer to `req` before the work that makes it; when the answer is
    /// written it counts against them and what it does not use is given back.
    pub fn reserve(&self, req: &Request, n: usize) -> bool {
        if !self.take(&req.addr, n) {
            return false;
        }
        req.held.set(req.held.get() + n);
        true
    }

    fn take(&self, addr: &str, n: usize) -> bool {
        let mut g = self.used.lock().unwrap();
        if g.0 + n > self.total || g.1.get(addr).copied().unwrap_or(0) + n > self.per_addr {
            return false;
        }
        g.0 += n;
        *g.1.entry(addr.to_string()).or_insert(0) += n;
        true
    }

    fn give(&self, addr: &str, n: usize) {
        let mut g = self.used.lock().unwrap();
        g.0 -= n;
        let left = g.1.get(addr).copied().unwrap_or(0).saturating_sub(n);
        if left > 0 {
            g.1.insert(addr.to_string(), left);
        } else {
            g.1.remove(addr);
        }
    }
}

/// A proxy the operator named with `--proxy`: one address, or a range written `address/bits` (a hosting
/// platform's proxies often share a range, such as 100.64.0.0/10, and change within it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProxyNet {
    ip: IpAddr,
    bits: u8,
}

impl ProxyNet {
    /// "203.0.113.7", "2001:db8::1" or a range like "100.64.0.0/10"; None when it is neither.
    pub fn parse(s: &str) -> Option<ProxyNet> {
        let (a, b) = match s.split_once('/') {
            Some((a, b)) => (a, Some(b)),
            None => (s, None),
        };
        let ip: IpAddr = a.parse().ok()?;
        let max = if ip.is_ipv4() { 32 } else { 128 };
        let bits = match b {
            None => max,
            // "/0" would trust every address in the world: refused
            Some("0") => return None,
            Some(b) => {
                if b.is_empty() || b.len() > 3 || !b.bytes().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                b.parse::<u8>().ok().filter(|&n| n <= max)?
            }
        };
        // a range must be written from its first address, so that what is trusted is what is read
        let n = ProxyNet { ip, bits };
        (n.base() == ip).then_some(n)
    }

    fn base(&self) -> IpAddr {
        match self.ip {
            IpAddr::V4(v) => {
                let m = if self.bits == 0 { 0 } else { u32::MAX << (32 - self.bits as u32) };
                IpAddr::V4((u32::from(v) & m).into())
            }
            IpAddr::V6(v) => {
                let m = if self.bits == 0 { 0 } else { u128::MAX << (128 - self.bits as u32) };
                IpAddr::V6((u128::from(v) & m).into())
            }
        }
    }

    pub fn contains(&self, a: &IpAddr) -> bool {
        match (self.ip, a) {
            (IpAddr::V4(_), IpAddr::V4(_)) | (IpAddr::V6(_), IpAddr::V6(_)) => {
                ProxyNet { ip: *a, bits: self.bits }.base() == self.base()
            }
            _ => false,
        }
    }
}

/// Linux error numbers of "out of descriptors or memory" (no libc crate here).
#[cfg(unix)]
mod libc_errno {
    pub const ENOMEM: i32 = 12;
    pub const ENFILE: i32 = 23;
    pub const EMFILE: i32 = 24;
    #[cfg(target_os = "linux")]
    pub const ENOBUFS: i32 = 105;
    #[cfg(not(target_os = "linux"))]
    pub const ENOBUFS: i32 = 55;
}
#[cfg(not(unix))]
mod libc_errno {
    pub const ENOMEM: i32 = -1;
    pub const ENFILE: i32 = -1;
    pub const EMFILE: i32 = -1;
    pub const ENOBUFS: i32 = -1;
}

/// Slots kept for addresses that hold no connection yet (of CONN_MAX).
const RESERVED_SLOTS: usize = 16;

/// Rolling window over which distinct inbound client addresses are counted for `/local/status`.
pub const INBOUND_WINDOW_SECS: u64 = 300;

/// Upper bound on distinct addresses kept per inbound surface (`/p2p/`, `/api/`, `/pool/`).
const INBOUND_MAX_ADDRS: usize = 16_384;

/// Maximum expired entries pruned during a single `record()` call so no request holds the lock
/// across a full table sweep after a quiet period; `count()` prunes all expired entries.
const PRUNE_BATCH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Surface {
    P2p,
    Api,
    Pool,
}

impl Surface {
    fn of(path: &str) -> Option<Self> {
        if path.starts_with("/p2p/") {
            Some(Self::P2p)
        } else if path.starts_with("/api/") {
            Some(Self::Api)
        } else if path.starts_with("/pool/") {
            Some(Self::Pool)
        } else {
            None
        }
    }
}

/// Normalizes an address for inbound counting: IPv4 exact (including IPv4-mapped IPv6), IPv6 /64.
fn addr_key(addr: &str) -> Option<IpAddr> {
    addr.parse::<IpAddr>().ok().map(slot_of)
}

/// Bounded rolling set of distinct normalized addresses seen within a monotonic time window.
/// `record` has expected amortized O(log cap) work (pruning at most `PRUNE_BATCH` expired entries
/// plus at most one LRU eviction per call; `HashMap` resizing is amortized); `count` prunes all
/// expired entries (clearing in one pass if every entry is stale) for an exact snapshot.
struct RecentAddrs {
    cap: usize,
    next_seq: u64,
    by_addr: HashMap<IpAddr, (f64, u64)>,
    by_seq: BTreeMap<u64, IpAddr>,
}

impl RecentAddrs {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            next_seq: 0,
            by_addr: HashMap::new(),
            by_seq: BTreeMap::new(),
        }
    }

    fn prune(&mut self, now: f64, window: f64, max_steps: usize) {
        if max_steps == usize::MAX {
            // timestamps are monotonic in seq order (read under this surface's lock), so if the
            // newest entry has expired every entry in the table has expired
            if let Some((_, &newest)) = self.by_seq.last_key_value() {
                if self.by_addr.get(&newest).is_none_or(|&(ts, _)| now - ts > window) {
                    self.by_addr.clear();
                    self.by_seq.clear();
                    return;
                }
            }
        }
        let mut removed = 0;
        while removed < max_steps {
            let Some((&seq, &addr)) = self.by_seq.first_key_value() else {
                break;
            };
            let expired = self.by_addr.get(&addr).is_none_or(|&(ts, _)| now - ts > window);
            if !expired {
                break;
            }
            if let Some(k) = self.by_seq.remove(&seq) {
                self.by_addr.remove(&k);
            }
            removed += 1;
        }
    }

    fn record(&mut self, key: IpAddr, now: f64, window: f64) {
        if self.cap == 0 {
            return;
        }
        self.prune(now, window, PRUNE_BATCH);
        self.next_seq = self.next_seq.wrapping_add(1);
        let seq = self.next_seq;
        if let Some((ts, old_seq)) = self.by_addr.get_mut(&key) {
            let prev = *old_seq;
            *ts = now;
            *old_seq = seq;
            self.by_seq.remove(&prev);
            self.by_seq.insert(seq, key);
            return;
        }
        while self.by_addr.len() >= self.cap {
            let Some((_, old_k)) = self.by_seq.pop_first() else { break };
            self.by_addr.remove(&old_k);
        }
        self.by_addr.insert(key, (now, seq));
        self.by_seq.insert(seq, key);
    }

    fn count(&mut self, now: f64, window: f64) -> usize {
        self.prune(now, window, usize::MAX);
        self.by_addr.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NetSnapshot {
    p2p: usize,
    api: usize,
    pool: usize,
    refused_too_many: u64,
    refused_busy: u64,
    refused_banned: u64,
}

/// Counts-only network metrics exposed on `/local/status`.
/// Each inbound surface has its own mutex so pruning one surface never delays another.
struct NetMetrics {
    cap: usize,
    t0: Instant,
    p2p: Mutex<RecentAddrs>,
    api: Mutex<RecentAddrs>,
    pool: Mutex<RecentAddrs>,
    refused_too_many: AtomicU64,
    refused_busy: AtomicU64,
    refused_banned: AtomicU64,
}

impl NetMetrics {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            t0: Instant::now(),
            p2p: Mutex::new(RecentAddrs::new(cap)),
            api: Mutex::new(RecentAddrs::new(cap)),
            pool: Mutex::new(RecentAddrs::new(cap)),
            refused_too_many: AtomicU64::new(0),
            refused_busy: AtomicU64::new(0),
            refused_banned: AtomicU64::new(0),
        }
    }

    fn mono(&self) -> f64 {
        self.t0.elapsed().as_secs_f64()
    }

    fn table(&self, surface: Surface) -> &Mutex<RecentAddrs> {
        match surface {
            Surface::P2p => &self.p2p,
            Surface::Api => &self.api,
            Surface::Pool => &self.pool,
        }
    }

    fn inc_too_many(&self) {
        self.refused_too_many.fetch_add(1, Ordering::Relaxed);
    }

    fn inc_busy(&self) {
        self.refused_busy.fetch_add(1, Ordering::Relaxed);
    }

    fn inc_banned(&self) {
        self.refused_banned.fetch_add(1, Ordering::Relaxed);
    }

    fn record_surface(&self, path: &str, addr: &str, now_override: Option<f64>) {
        let Some(surface) = Surface::of(path) else { return };
        let Some(key) = addr_key(addr) else { return };
        let mut g = self.table(surface).lock().unwrap_or_else(|e| e.into_inner());
        // read mono() while holding the surface lock so seq order stays monotonic with timestamps
        let now = now_override.unwrap_or_else(|| self.mono());
        g.record(key, now, INBOUND_WINDOW_SECS as f64);
    }

    fn record_inbound(&self, path: &str, addr: &str) {
        self.record_surface(path, addr, None);
    }

    #[cfg(test)]
    fn record_inbound_at(&self, path: &str, addr: &str, now: f64) {
        self.record_surface(path, addr, Some(now));
    }

    fn surface_count(&self, surface: Surface, now_override: Option<f64>) -> usize {
        let mut g = self.table(surface).lock().unwrap_or_else(|e| e.into_inner());
        let now = now_override.unwrap_or_else(|| self.mono());
        g.count(now, INBOUND_WINDOW_SECS as f64)
    }

    fn snapshot_with(&self, now_override: Option<f64>) -> NetSnapshot {
        NetSnapshot {
            p2p: self.surface_count(Surface::P2p, now_override),
            api: self.surface_count(Surface::Api, now_override),
            pool: self.surface_count(Surface::Pool, now_override),
            refused_too_many: self.refused_too_many.load(Ordering::Relaxed),
            refused_busy: self.refused_busy.load(Ordering::Relaxed),
            refused_banned: self.refused_banned.load(Ordering::Relaxed),
        }
    }

    #[cfg(test)]
    fn snapshot_at(&self, now: f64) -> NetSnapshot {
        self.snapshot_with(Some(now))
    }

    fn snapshot(&self) -> NetSnapshot {
        self.snapshot_with(None)
    }
}

/// Where a connection is in a request; all but `Busy` can be closed to make room.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// waiting for the first byte of a request
    Idle,
    /// the head is arriving
    Head,
    /// the body is arriving
    Body,
    /// the request is being decided or answered
    Busy,
}

/// Penalty points for a head or body that did not arrive in time.
const LATE_POINTS: u32 = 2;

struct Slot {
    /// the address the connection counts against; a named proxy's connection has none until its
    /// first request names the forwarded address
    owner: Option<IpAddr>,
    phase: Phase,
    /// since when the connection has been in this phase
    since: Instant,
    stream: TcpStream,
}

/// The open connections. A slot is given back by `release`, which may be called any number of times.
#[derive(Default)]
struct Conns {
    next: u64,
    slots: HashMap<u64, Slot>,
}

impl Conns {
    fn held_by(&self, owner: IpAddr) -> usize {
        self.slots.values().filter(|s| s.owner == Some(owner)).count()
    }

    /// Closes and forgets the connection that has waited longest for a request to arrive (of `owner`
    /// only, if given), never `keep`: an idle or head-reading one, else the slowest body.
    fn evict(&mut self, owner: Option<IpAddr>, keep: Option<u64>) -> bool {
        let oldest = self
            .slots
            .iter()
            .filter(|(id, s)| Some(**id) != keep && (owner.is_none() || s.owner == owner))
            .filter_map(|(id, s)| match s.phase {
                Phase::Idle | Phase::Head => Some((0, s.since, *id)),
                Phase::Body => Some((1, s.since, *id)),
                Phase::Busy => None,
            })
            .min();
        let Some((_, _, id)) = oldest else { return false };
        if let Some(s) = self.slots.remove(&id) {
            let _ = s.stream.shutdown(Shutdown::Both);
        }
        true
    }

    /// A slot for a new connection, or None (the caller answers 503). `owner` None is a named proxy's
    /// connection: only the total counts until its requests name the visitors.
    fn admit(
        &mut self,
        owner: Option<IpAddr>,
        stream: TcpStream,
        now: Instant,
        lim: &super::limits::NetLimits,
    ) -> Option<u64> {
        if let Some(o) = owner {
            if self.held_by(o) >= lim.conn_per_addr && !self.evict(Some(o), None) {
                return None;
            }
        }
        let fresh = owner.is_none_or(|o| self.held_by(o) == 0);
        let free = lim.conn_max.saturating_sub(self.slots.len());
        let room = if fresh { free > 0 } else { free > reserved(lim) };
        if !room && !self.evict(None, None) {
            return None;
        }
        self.next += 1;
        self.slots.insert(
            self.next,
            Slot {
                owner,
                phase: Phase::Idle,
                since: now,
                stream,
            },
        );
        Some(self.next)
    }

    /// The connection `id` serves a visitor named by its proxy. False when it must be refused: that
    /// visitor holds its share and none of its other connections can give way, or holds some and the
    /// table is down to the slots kept for new addresses.
    fn claim(&mut self, id: u64, owner: IpAddr, lim: &super::limits::NetLimits) -> bool {
        if !self.slots.contains_key(&id) {
            return false;
        }
        // a connection that already counts for this visitor keeps its slot; only a change of owner
        // is held to the slots kept for new addresses
        let changes = self.slots.get(&id).is_some_and(|s| s.owner != Some(owner));
        let others = self.slots.iter().filter(|(i, s)| **i != id && s.owner == Some(owner)).count();
        let free = lim.conn_max.saturating_sub(self.slots.len());
        if changes && others > 0 && free <= reserved(lim) && !self.evict(None, Some(id)) {
            return false;
        }
        if let Some(s) = self.slots.get_mut(&id) {
            s.owner = Some(owner);
        }
        while self.held_by(owner) > lim.conn_per_addr {
            if !self.evict(Some(owner), Some(id)) {
                if let Some(s) = self.slots.get_mut(&id) {
                    s.owner = None;
                }
                return false;
            }
        }
        true
    }

    /// Notes that `id` is now in `phase` (since `now`). False when it was evicted: it must stop.
    fn set_phase(&mut self, id: u64, phase: Phase, now: Instant) -> bool {
        match self.slots.get_mut(&id) {
            Some(s) => {
                s.phase = phase;
                s.since = now;
                true
            }
            None => false,
        }
    }

    fn release(&mut self, id: u64) {
        self.slots.remove(&id);
    }

    /// Current open connections and distinct address owners holding them.
    fn counts(&self) -> (usize, usize) {
        let mut addrs = HashSet::with_capacity(self.slots.len());
        for s in self.slots.values() {
            if let Some(o) = s.owner {
                addrs.insert(o);
            }
        }
        (self.slots.len(), addrs.len())
    }
}

/// The slots kept for addresses that hold none.
fn reserved(lim: &super::limits::NetLimits) -> usize {
    RESERVED_SLOTS.min(lim.conn_max / 4)
}

/// Gives a connection's slot back when the thread serving it ends, however it ends.
struct SlotGuard {
    conns: Arc<Mutex<Conns>>,
    id: u64,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.conns.lock().unwrap_or_else(|e| e.into_inner()).release(self.id);
    }
}

pub struct Server {
    pub routes: Vec<Route>,
    pub port: u16,
    pub host: String,
    proxies: Vec<ProxyNet>,
    /// private-range addresses already named in the "is this your proxy?" hint (at most 32)
    hinted: Mutex<Vec<IpAddr>>,
    conns: Arc<Mutex<Conns>>,
    metrics: NetMetrics,
    pub answers: Budget,
    stopping: AtomicBool,
    listener: Mutex<Option<TcpListener>>,
}

/// A private, shared (100.64.0.0/10), unique-local or link-local address: where a hosting platform's own proxy sits.
fn is_inner(a: &IpAddr) -> bool {
    match a {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_private() || v.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        IpAddr::V6(v) => (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

fn is_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+.^_`|~-".contains(&c))
}

fn value_ok(s: &[u8]) -> bool {
    s.iter().all(|&c| (0x20..=0x7e).contains(&c) || c == b'\t')
}

const UNIQUE: &[&str] = &[
    "content-length",
    "host",
    "origin",
    "x-goose-token",
    "transfer-encoding",
    "expect",
    "content-type",
    "connection",
];

impl Server {
    pub fn bind(host: &str, port: u16, routes: Vec<Route>, proxies: Vec<ProxyNet>, node_lim: &super::limits::NetLimits) -> std::io::Result<Server> {
        let addr: SocketAddr = format!("{}:{}", if host.contains(':') { format!("[{host}]") } else { host.to_string() }, port)
            .parse()
            .map_err(|_| std::io::Error::other("bad listen address"))?;
        let l = TcpListener::bind(addr)?;
        let port = l.local_addr()?.port();
        Ok(Server {
            routes,
            port,
            host: host.to_string(),
            proxies,
            hinted: Mutex::new(Vec::new()),
            conns: Arc::new(Mutex::new(Conns::default())),
            metrics: NetMetrics::new(node_lim.table_addrs.min(INBOUND_MAX_ADDRS)),
            answers: Budget {
                total: node_lim.answer_budget,
                per_addr: node_lim.answer_per_addr,
                used: Mutex::new((0, HashMap::new())),
            },
            stopping: AtomicBool::new(false),
            listener: Mutex::new(Some(l)),
        })
    }

    fn is_proxy(&self, a: &IpAddr) -> bool {
        self.proxies.iter().any(|p| p.contains(a))
    }

    fn conns(&self) -> std::sync::MutexGuard<'_, Conns> {
        self.conns.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Connections open now.
    pub fn open_conns(&self) -> usize {
        self.conns().slots.len()
    }

    /// Open connections and distinct address owners holding them now.
    pub(crate) fn conn_counts(&self) -> (usize, usize) {
        self.conns().counts()
    }

    /// Counts-only network metrics for `/local/status` (no visitor addresses are returned).
    pub fn net_stats(&self, max_conns: usize, (peers_active, peers_known, peers_proven): (usize, usize, usize)) -> Value {
        let (open_conns, open_addrs) = self.conn_counts();
        let s = self.metrics.snapshot();
        json!({
            "open_conns": open_conns,
            "max_conns": max_conns,
            "open_addrs": open_addrs,
            "inbound_window_secs": INBOUND_WINDOW_SECS,
            "inbound_max_addrs": self.metrics.cap,
            "inbound_p2p": s.p2p,
            "inbound_api": s.api,
            "inbound_pool": s.pool,
            "peers_active": peers_active,
            "peers_known": peers_known,
            "peers_proven": peers_proven,
            "refused_too_many": s.refused_too_many,
            "refused_busy": s.refused_busy,
            "refused_banned": s.refused_banned,
        })
    }

    /// How long a connection may wait for its first byte, `base` seconds when the table is half empty,
    /// less and less as it fills (down to a tenth), so a crowd of idle connections gives way sooner.
    fn idle_allowance(&self, base: f64, lim: &super::limits::NetLimits) -> f64 {
        let fill = self.open_conns() as f64 / lim.conn_max.max(1) as f64;
        base * (2.0 * (1.0 - fill)).clamp(0.1, 1.0)
    }

    pub fn start(node: &Arc<Node>) {
        let l = node.server.listener.lock().unwrap().take().expect("started twice");
        let n = node.clone();
        std::thread::Builder::new()
            .name("http-accept".into())
            .spawn(move || {
                for s in l.incoming() {
                    if n.server.stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    let s = match s {
                        Ok(s) => s,
                        Err(e) => {
                            // out of descriptors or memory: wait a moment, do not spin
                            if matches!(e.raw_os_error(), Some(libc_errno::EMFILE | libc_errno::ENFILE | libc_errno::ENOBUFS | libc_errno::ENOMEM)) {
                                std::thread::sleep(Duration::from_millis(50));
                            }
                            continue;
                        }
                    };
                    accept(&n, s);
                }
            })
            .unwrap();
    }

    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        // unblock the accepting thread
        let _ = TcpStream::connect_timeout(
            &format!("127.0.0.1:{}", self.port).parse().unwrap(),
            Duration::from_millis(200),
        );
    }
}

/// Connections count per address, and an IPv6 /64 is one address (one machine has a whole /64).
/// An IPv4 address written as IPv6 (`::ffff:a.b.c.d`) is that IPv4 address.
fn slot_of(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(a) => {
            let mut o = a.octets();
            o[8..].fill(0);
            IpAddr::V6(o.into())
        }
        v4 => v4,
    }
}

fn accept(node: &Arc<Node>, mut s: TcpStream) {
    let srv = &node.server;
    let lim = &node.lim;
    let Ok(peer) = s.peer_addr() else { return };
    let ip = peer.ip().to_canonical();
    let slot = slot_of(ip);
    let _ = s.set_nodelay(true);
    let proxied = srv.is_proxy(&ip);
    if !proxied && node.guard.is_banned(&ip.to_string()) {
        srv.metrics.inc_banned();
        let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
        let _ = s.write_all(&answer_bytes(403, &error_obj("not_allowed", "refused"), false, false));
        return;
    }
    // a named proxy's connections are counted per visitor, once the request names it
    let Ok(held) = s.try_clone() else { return };
    let Some(id) = srv.conns().admit((!proxied).then_some(slot), held, Instant::now(), lim) else {
        srv.metrics.inc_busy();
        let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
        let _ = s.write_all(&answer_bytes(503, &error_obj("busy", "too many connections"), false, false));
        return;
    };
    // the slot goes back when the thread ends, and when it could not even start
    let guard = SlotGuard { conns: srv.conns.clone(), id };
    let n = node.clone();
    let _ = std::thread::Builder::new()
        .name("http-conn".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let _guard = guard;
            serve(&n, s, ip, id);
        });
}

enum Stage {
    Closed,
    /// the deadline of the stage passed
    Late,
    Fail(u16, &'static str, String),
}

/// Reads into `buf` until `done(buf)` or the deadline; Err when closed, late or refused by `done`.
fn read_until(s: &mut TcpStream, buf: &mut Vec<u8>, deadline: Instant, mut done: impl FnMut(&[u8]) -> Result<bool, Stage>) -> Result<(), Stage> {
    let mut chunk = [0u8; 65536];
    loop {
        if done(buf)? {
            return Ok(());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Stage::Late);
        }
        let _ = s.set_read_timeout(Some(left.max(Duration::from_millis(1))));
        match s.read(&mut chunk) {
            Ok(0) => return Err(Stage::Closed),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                return Err(Stage::Late)
            }
            Err(_) => return Err(Stage::Closed),
        }
    }
}

/// Waits for the first byte of a request: up to `base` seconds, fewer while the table is filling.
/// Err when the connection closed, was closed to make room, or waited too long.
fn wait_first_byte(node: &Arc<Node>, s: &mut TcpStream, buf: &mut Vec<u8>, base: f64) -> Result<(), ()> {
    let since = Instant::now();
    let mut chunk = [0u8; 65536];
    loop {
        let allowed = node.server.idle_allowance(base, &node.lim);
        let left = Duration::from_secs_f64(allowed).saturating_sub(since.elapsed());
        if left.is_zero() {
            return Err(());
        }
        let _ = s.set_read_timeout(Some(left.min(Duration::from_millis(500)).max(Duration::from_millis(1))));
        match s.read(&mut chunk) {
            Ok(0) => return Err(()),
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                return Ok(());
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return Err(()),
        }
    }
}

/// Looks for the end of a request head while its bytes come in. Each step searches only what is new since the
/// last one (and the few bytes before it that could begin a line ending), so a head costs the same in one piece
/// or in many.
#[derive(Default)]
struct HeadSearch {
    /// this much of the buffer has been searched
    seen: usize,
    /// where the first line ends
    line: Option<usize>,
}

impl HeadSearch {
    /// `b` is the same buffer as in the last step, with more at its end: where the head ends (its blank line
    /// starts), None while it goes on, Err when it is refused.
    fn step(&mut self, b: &[u8], lim: &super::limits::NetLimits) -> Result<Option<usize>, Stage> {
        let seen = std::mem::replace(&mut self.seen, b.len());
        self.line = self.line.or_else(|| find_new(b, b"\n", seen));
        if self.line.map_or(b.len() > lim.request_line_max, |i| i > lim.request_line_max) {
            return Err(Stage::Fail(413, "too_large", "request line too long".into()));
        }
        if let Some(end) = find_new(b, b"\r\n\r\n", seen) {
            return Ok(Some(end));
        }
        if [&b"\n\n"[..], b"\r\n\n", b"\n\r\n"].iter().any(|n| find_new(b, n, seen).is_some()) {
            return Err(Stage::Fail(400, "bad_request", "bare line ending".into()));
        }
        if b.len() > lim.request_line_max + lim.header_lines_max * (lim.header_line_max + 2) + 4 {
            return Err(Stage::Fail(413, "too_large", "headers too long".into()));
        }
        Ok(None)
    }
}

fn serve(node: &Arc<Node>, mut s: TcpStream, ip: IpAddr, id: u64) {
    let lim = node.lim.clone();
    let srv = &node.server;
    let mut buf: Vec<u8> = Vec::new();
    let mut first = true;
    loop {
        // the head: a connection waits for its first byte (IDLE_SECONDS at most, less when the table is
        // filling; HEAD_SECONDS for a new one), then HEAD_SECONDS for the rest
        if buf.is_empty() {
            if !srv.conns().set_phase(id, Phase::Idle, Instant::now()) {
                return;
            }
            let base = if first { lim.head_seconds } else { lim.idle_seconds };
            if wait_first_byte(node, &mut s, &mut buf, base).is_err() {
                return;
            }
        }
        // the first byte is in: it can still be closed to make room until the head is complete
        if !srv.conns().set_phase(id, Phase::Head, Instant::now()) {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs_f64(lim.head_seconds);
        first = false;
        let (mut search, mut end) = (HeadSearch::default(), None);
        let r = read_until(&mut s, &mut buf, deadline, |b| {
            end = search.step(b, &lim)?;
            Ok(end.is_some())
        });
        match r {
            Ok(()) => {}
            Err(Stage::Closed) => return,
            Err(Stage::Late) => {
                // behind a named proxy the visitor is not known yet
                if !srv.is_proxy(&ip) {
                    node.guard.add_points(&ip.to_string(), LATE_POINTS);
                }
                return;
            }
            Err(Stage::Fail(st, e, d)) => {
                write_answer(&mut s, &lim, &answer_bytes(st, &error_obj(e, &d), false, false), false);
                return;
            }
        }
        if !srv.conns().set_phase(id, Phase::Busy, Instant::now()) {
            return;
        }
        let Some(end) = end else { return };
        let raw: Vec<u8> = buf[..end].to_vec();
        buf.drain(..end + 4);
        let (mut req, keep) = match parse_head(srv, &lim, &raw, ip) {
            Ok(x) => x,
            Err(e) => {
                write_answer(&mut s, &lim, &answer_bytes(e.status, &error_obj(e.error, &e.detail), false, false), false);
                return;
            }
        };
        // A web page may read every answer of a public node under `/api/` and `/pool/`, a refusal too: they hold
        // nothing that is not public and the node keeps no login a page could borrow. `/local/` is never read by a
        // page, and neither is any answer of a node that is not public.
        let cors = node.public && (req.path.starts_with("/api/") || req.path.starts_with("/pool/"));
        let (route_i, need) = match admit(node, &mut req, id) {
            Ok(x) => x,
            Err(e) => {
                // a read that is refused (403, 404, 429) has no body to skip: the connection can stay
                let stay = keep
                    && req.method == "GET"
                    && matches!(e.status, 403 | 404 | 429)
                    && req.header("content-length").is_none()
                    && req.header("transfer-encoding").is_none();
                write_answer(&mut s, &lim, &answer_bytes(e.status, &error_obj(e.error, &e.detail), stay, cors), stay);
                if stay {
                    continue;
                }
                return;
            }
        };
        if need > 0 {
            if !srv.conns().set_phase(id, Phase::Body, Instant::now()) {
                return;
            }
            let deadline = Instant::now() + Duration::from_secs_f64(lim.body_seconds);
            match read_until(&mut s, &mut buf, deadline, |b| Ok(b.len() >= need)) {
                Ok(()) => {}
                Err(Stage::Late) => {
                    node.guard.add_points(&req.addr, LATE_POINTS);
                    return;
                }
                Err(_) => return,
            }
            if !srv.conns().set_phase(id, Phase::Busy, Instant::now()) {
                return;
            }
            req.body = buf.drain(..need).collect();
        }
        enum ResponseKind {
            Ok,
            TooMany,
            Busy,
            OtherErr,
        }
        let route = &srv.routes[route_i];
        let (kind, data) = match (route.handler)(node, &req) {
            Ok((st, obj)) => (
                if (200..300).contains(&st) { ResponseKind::Ok } else { ResponseKind::OtherErr },
                answer_bytes(st, &obj, keep, cors),
            ),
            Err(e) => {
                let kind = if e.status == 429 {
                    ResponseKind::TooMany
                } else if e.status == 503 && e.error == "busy" {
                    ResponseKind::Busy
                } else {
                    ResponseKind::OtherErr
                };
                (kind, answer_bytes(e.status, &error_obj(e.error, &e.detail), keep, cors))
            }
        };
        let (held, n) = (req.held.take(), data.len());
        let (kind, data, taken) = if n <= held {
            srv.answers.give(&req.addr, held - n);
            (kind, data, n)
        } else if srv.answers.take(&req.addr, n - held) {
            (kind, data, n)
        } else {
            drop(data);
            srv.answers.give(&req.addr, held);
            (
                ResponseKind::Busy,
                answer_bytes(503, &error_obj("busy", "too many answers waiting"), keep, cors),
                0,
            )
        };
        match kind {
            ResponseKind::TooMany => srv.metrics.inc_too_many(),
            ResponseKind::Busy => srv.metrics.inc_busy(),
            ResponseKind::Ok | ResponseKind::OtherErr => {}
        }
        let written = write_bytes(&mut s, &lim, &data);
        drop(data);
        if taken > 0 {
            srv.answers.give(&req.addr, taken);
        }
        if written && matches!(kind, ResponseKind::Ok) {
            srv.metrics.record_inbound(&req.path, &req.addr);
        }
        if written && !keep {
            linger(&mut s);
        }
        if !written || !keep {
            return;
        }
    }
}

/// Writes `data` within `WRITE_SECONDS`. Returns true only when every byte was written.
fn write_bytes(s: &mut TcpStream, lim: &super::limits::NetLimits, data: &[u8]) -> bool {
    let deadline = Instant::now() + Duration::from_secs_f64(lim.write_seconds);
    let mut off = 0;
    while off < data.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        let _ = s.set_write_timeout(Some(left));
        match s.write(&data[off..(off + 262144).min(data.len())]) {
            Ok(0) => return false,
            Ok(n) => off += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    true
}

/// After a `Connection: close` answer, shut down the write half and linger briefly so the client
/// can read the answer cleanly.
fn linger(s: &mut TcpStream) {
    let _ = s.shutdown(Shutdown::Write);
    let end = Instant::now() + Duration::from_secs(2);
    let mut left = 1_500_000usize;
    let mut chunk = [0u8; 65536];
    while left > 0 {
        let t = end.saturating_duration_since(Instant::now());
        if t.is_zero() {
            break;
        }
        let _ = s.set_read_timeout(Some(t));
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => left = left.saturating_sub(n),
        }
    }
}

/// Writes an answer with WRITE_SECONDS; without `keep` the connection lingers for a moment so the
/// client can read the answer. False if the connection is finished with.
fn write_answer(s: &mut TcpStream, lim: &super::limits::NetLimits, data: &[u8], keep: bool) -> bool {
    if !write_bytes(s, lim, data) {
        return false;
    }
    if !keep {
        linger(s);
        return false;
    }
    true
}

fn parse_head(srv: &Server, lim: &super::limits::NetLimits, raw: &[u8], ip: IpAddr) -> Result<(Request, bool), Refused> {
    let lines: Vec<&[u8]> = raw.split(|&c| c == b'\n').collect();
    // every line but the last ended in \r\n (the head ended in \r\n\r\n)
    let mut ls = Vec::with_capacity(lines.len());
    for (i, l) in lines.iter().enumerate() {
        let l: &[u8] = if i + 1 < lines.len() {
            l.strip_suffix(b"\r").ok_or_else(|| Refused::new("bad_request", "bare line ending", 400))?
        } else {
            l
        };
        if l.contains(&b'\r') {
            return Err(Refused::new("bad_request", "bare line ending", 400));
        }
        ls.push(l);
    }
    if ls.len() - 1 > lim.header_lines_max {
        return Err(Refused::new("too_large", "too many header lines", 413));
    }
    if ls.iter().any(|x| x.len() > lim.header_line_max) {
        return Err(Refused::new("too_large", "a header line is too long", 413));
    }
    let parts: Vec<&[u8]> = ls[0].split(|&c| c == b' ').collect();
    let method_ok = |m: &[u8]| (1..=8).contains(&m.len()) && m.iter().all(|c| c.is_ascii_uppercase());
    if parts.len() != 3 || !method_ok(parts[0]) || !(parts[2] == b"HTTP/1.1" || parts[2] == b"HTTP/1.0") {
        return Err(Refused::new("bad_request", "request line", 400));
    }
    let target = parts[1];
    if !target.starts_with(b"/") || !value_ok(target) || target.contains(&b'#') {
        return Err(Refused::new("bad_request", "target", 400));
    }
    let mut headers: HashMap<String, String> = HashMap::new();
    for ln in &ls[1..] {
        let Some(c) = ln.iter().position(|&x| x == b':') else {
            return Err(Refused::new("bad_request", "header line", 400));
        };
        let name = std::str::from_utf8(&ln[..c]).unwrap_or("");
        if !is_token(name) {
            return Err(Refused::new("bad_request", "header line", 400));
        }
        let v = &ln[c + 1..];
        let v = std::str::from_utf8(v).map_err(|_| Refused::new("bad_request", "header value", 400))?;
        let v = v.trim_matches(|ch| ch == ' ' || ch == '\t');
        if !value_ok(v.as_bytes()) {
            return Err(Refused::new("bad_request", "header value", 400));
        }
        let name = name.to_ascii_lowercase();
        if let Some(old) = headers.get_mut(&name) {
            if UNIQUE.contains(&name.as_str()) {
                return Err(Refused::new("bad_request", "a header twice", 400));
            }
            old.push(',');
            old.push_str(v);
        } else {
            headers.insert(name, v.to_string());
        }
    }
    let target = std::str::from_utf8(target).unwrap();
    let (path, qs) = target.split_once('?').unwrap_or((target, ""));
    let query = parse_query(qs, lim.query_max)?;
    let keep = parts[2] == b"HTTP/1.1" && !headers.get("connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
    let ip_s = ip.to_string();
    Ok((
        Request {
            method: std::str::from_utf8(parts[0]).unwrap().to_string(),
            path: path.to_string(),
            query,
            headers,
            body: Vec::new(),
            addr: ip_s.clone(),
            sock_addr: ip_s,
            port: srv.port,
            held: std::cell::Cell::new(0),
        },
        keep,
    ))
}

/// Everything decided before one byte of the body is read. Returns (route, body length).
fn admit(node: &Arc<Node>, req: &mut Request, id: u64) -> Result<(usize, usize), Refused> {
    let srv = &node.server;
    if req.method != "GET" && req.method != "POST" {
        return Err(Refused::new("bad_request", "method", 400));
    }
    // X-Forwarded-For only from a proxy the operator named, its last entry
    if let Ok(sock_ip) = req.sock_addr.parse::<IpAddr>() {
        if !srv.is_proxy(&sock_ip) && req.header("x-forwarded-for").is_some() && (is_inner(&sock_ip) || sock_ip.is_loopback()) {
            // a hint for the operator, once per address: this looks like a proxy that is not named
            let mut h = srv.hinted.lock().unwrap();
            if h.len() < 32 && !h.contains(&sock_ip) {
                h.push(sock_ip);
                let more = if sock_ip.is_loopback() { "" } else { ", or the range it belongs to such as 100.64.0.0/10 (TRUSTED_PROXY)" };
                log::warn(&format!(
                    "a request with X-Forwarded-For came from {sock_ip}: if that is your own proxy, name it with --proxy {sock_ip}{more}; without that every visitor counts as one address"
                ));
            }
        }
        if srv.is_proxy(&sock_ip) {
            // the visitor named by the proxy, else the proxy itself, holds this connection
            let mut owner = sock_ip;
            if let Some(x) = req.header("x-forwarded-for") {
                let last = x.rsplit(',').next().unwrap_or("").trim();
                let a: IpAddr = last.parse().map_err(|_| Refused::new("bad_request", "X-Forwarded-For", 400))?;
                // some proxies write an IPv4 visitor as ::ffff:a.b.c.d
                let a = a.to_canonical();
                req.addr = a.to_string();
                owner = a;
            }
            if !srv.conns().claim(id, slot_of(owner), &node.lim) {
                srv.metrics.inc_busy();
                return Err(Refused::new("busy", "too many connections", 503));
            }
        }
    }
    if node.guard.is_banned(&req.addr) {
        srv.metrics.inc_banned();
        return Err(Refused::new("not_allowed", "this address is refused for a time", 403));
    }
    let kind = if req.path.starts_with("/pool/") {
        Kind::Pool
    } else if req.method == "POST" {
        Kind::Post
    } else {
        Kind::Read
    };
    if !node.guard.allow(&req.addr, kind) {
        srv.metrics.inc_too_many();
        return Err(Refused::new("too_many", "slow down", 429));
    }
    let Some(i) = srv.routes.iter().position(|r| r.method == req.method && r.path == req.path) else {
        if srv.routes.iter().any(|r| r.path == req.path) {
            return Err(Refused::new("bad_request", "method not allowed for this call", 400));
        }
        return Err(Refused::new("not_found", "no such call", 404));
    };
    let route = &srv.routes[i];
    if let Some(c) = route.check {
        c(node, req)?;
    }
    if req.header("transfer-encoding").is_some() {
        return Err(Refused::new("bad_request", "Transfer-Encoding is not accepted", 400));
    }
    if req.header("expect").is_some() {
        return Err(Refused::new("bad_request", "Expect is not accepted", 400));
    }
    let cl = req.header("content-length");
    if let Some(v) = cl {
        let ok = !v.is_empty() && v.len() <= 10 && v.bytes().all(|c| c.is_ascii_digit()) && (v == "0" || !v.starts_with('0'));
        if !ok {
            return Err(Refused::new("bad_request", "Content-Length", 400));
        }
    }
    if req.method == "POST" {
        if cl.is_none() {
            return Err(Refused::new("bad_request", "Content-Length is required", 400));
        }
    } else if cl.is_some_and(|v| v != "0") {
        return Err(Refused::new("bad_request", "a GET has no body", 400));
    }
    let n: usize = cl.map(|v| v.parse().unwrap_or(usize::MAX)).unwrap_or(0);
    if n > route.max_body {
        return Err(Refused::new(
            "too_large",
            format!("the body of this call is at most {} bytes", route.max_body),
            413,
        ));
    }
    let _ = log::debug;
    Ok((i, n))
}

#[cfg(test)]
mod inner_tests {
    use super::is_inner;

    #[test]
    fn only_private_shared_and_local_addresses_get_the_proxy_hint() {
        for yes in ["10.1.2.3", "172.16.0.9", "192.168.1.1", "100.64.0.2", "100.127.255.1", "169.254.1.1", "fd12::1", "fe80::1"] {
            assert!(is_inner(&yes.parse().unwrap()), "{yes}");
        }
        for no in ["8.8.8.8", "100.63.0.1", "100.128.0.1", "172.32.0.1", "20.161.70.164", "2001:db8::1"] {
            assert!(!is_inner(&no.parse().unwrap()), "{no}");
        }
    }
}

#[cfg(test)]
mod proxy_net_tests {
    use super::ProxyNet;

    #[test]
    fn an_address_or_a_range_names_a_proxy() {
        let one = ProxyNet::parse("203.0.113.7").unwrap();
        assert!(one.contains(&"203.0.113.7".parse().unwrap()));
        assert!(!one.contains(&"203.0.113.8".parse().unwrap()));
        let r = ProxyNet::parse("100.64.0.0/10").unwrap();
        for yes in ["100.64.0.1", "100.64.0.22", "100.127.255.254"] {
            assert!(r.contains(&yes.parse().unwrap()), "{yes}");
        }
        for no in ["100.63.255.255", "100.128.0.0", "10.0.0.1", "8.8.8.8", "::1"] {
            assert!(!r.contains(&no.parse().unwrap()), "{no}");
        }
        let v6 = ProxyNet::parse("fd12::/16").unwrap();
        assert!(v6.contains(&"fd12:1:2::3".parse().unwrap()));
        assert!(!v6.contains(&"fd13::1".parse().unwrap()));
        assert!(!v6.contains(&"100.64.0.1".parse().unwrap()));
    }

    #[test]
    fn a_range_must_start_at_its_first_address_and_fit_the_family() {
        for bad in ["100.64.0.1/10", "100.64.0.0/33", "::/129", "100.64.0.0/", "100.64.0.0/-1", "/8", "x", "100.64.0.0/ 10", ""] {
            assert!(ProxyNet::parse(bad).is_none(), "{bad:?}");
        }
        // a range that holds every address would make X-Forwarded-For free to forge
        assert!(ProxyNet::parse("0.0.0.0/0").is_none());
        assert!(ProxyNet::parse("0.0.0.0/1").is_some());
    }
}

#[cfg(test)]
mod conns_tests {
    use super::*;
    use crate::net::limits::NetLimits;

    /// Both ends of a connection on this machine.
    fn pair(l: &TcpListener) -> (TcpStream, TcpStream) {
        let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s, _) = l.accept().unwrap();
        (s, c)
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn a_full_table_closes_the_longest_idle_connection_and_never_one_in_service() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let lim = NetLimits {
            conn_max: 4,
            ..NetLimits::default()
        };
        let mut t = Conns::default();
        let t0 = Instant::now();
        let mut ends = Vec::new();
        let mut ids = Vec::new();
        for i in 0..4u8 {
            let (s, c) = pair(&l);
            ends.push(c);
            ids.push(
                t.admit(
                    Some(ip(&format!("203.0.113.{i}"))),
                    s,
                    t0 + Duration::from_secs(i as u64),
                    &lim,
                )
                .unwrap(),
            );
        }
        // the first is in service: the second, the longest idle, gives way
        assert!(t.set_phase(ids[0], Phase::Busy, Instant::now()));
        let (s, c) = pair(&l);
        ends.push(c);
        let id = t
            .admit(Some(ip("203.0.113.9")), s, t0 + Duration::from_secs(9), &lim)
            .unwrap();
        assert_eq!(t.slots.len(), 4);
        assert!(t.slots.contains_key(&ids[0]) && !t.slots.contains_key(&ids[1]));
        let mut b = [0u8; 1];
        assert_eq!(ends[1].read(&mut b).unwrap(), 0);
        // an evicted connection learns it when it next marks itself
        assert!(!t.set_phase(ids[1], Phase::Busy, Instant::now()));
        // with everything in service a newcomer is refused
        for i in [ids[0], ids[2], ids[3], id] {
            t.set_phase(i, Phase::Busy, Instant::now());
        }
        let (s, _c) = pair(&l);
        assert!(t.admit(Some(ip("203.0.113.77")), s, t0, &lim).is_none());
    }

    #[test]
    fn an_address_at_its_share_gives_up_its_own_idle_connection_only() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let lim = NetLimits {
            conn_per_addr: 2,
            ..NetLimits::default()
        };
        let mut t = Conns::default();
        let t0 = Instant::now();
        let mut ends = Vec::new();
        let mut add = |t: &mut Conns, a: &str, secs: u64| {
            let (s, c) = pair(&l);
            ends.push(c);
            t.admit(Some(ip(a)), s, t0 + Duration::from_secs(secs), &lim)
        };
        let other = add(&mut t, "198.51.100.1", 0).unwrap();
        let a1 = add(&mut t, "203.0.113.1", 1).unwrap();
        let a2 = add(&mut t, "203.0.113.1", 2).unwrap();
        let a3 = add(&mut t, "203.0.113.1", 3).unwrap();
        assert!(t.slots.contains_key(&other) && t.slots.contains_key(&a2) && t.slots.contains_key(&a3));
        assert!(!t.slots.contains_key(&a1));
        // none idle: refused
        t.set_phase(a2, Phase::Busy, Instant::now());
        t.set_phase(a3, Phase::Busy, Instant::now());
        assert!(add(&mut t, "203.0.113.1", 4).is_none());
    }

    #[test]
    fn the_last_slots_are_for_addresses_that_hold_none() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let lim = NetLimits {
            conn_max: 64,
            conn_per_addr: 64,
            ..NetLimits::default()
        };
        let mut t = Conns::default();
        let t0 = Instant::now();
        let mut ends = Vec::new();
        let mut ids = Vec::new();
        for _ in 0..(64 - 16) {
            let (s, c) = pair(&l);
            ends.push(c);
            ids.push(t.admit(Some(ip("203.0.113.1")), s, t0, &lim).unwrap());
        }
        for &i in &ids {
            t.set_phase(i, Phase::Busy, Instant::now());
        }
        // that address cannot take a reserved slot, a new one can
        let (s, c) = pair(&l);
        ends.push(c);
        assert!(t.admit(Some(ip("203.0.113.1")), s, t0, &lim).is_none());
        let (s, c) = pair(&l);
        ends.push(c);
        assert!(t.admit(Some(ip("203.0.113.2")), s, t0, &lim).is_some());
    }

    #[test]
    fn a_named_proxys_visitors_are_counted_one_by_one() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let lim = NetLimits {
            conn_per_addr: 2,
            ..NetLimits::default()
        };
        let mut t = Conns::default();
        let t0 = Instant::now();
        let mut ends = Vec::new();
        let mut ids = Vec::new();
        for _ in 0..5 {
            let (s, c) = pair(&l);
            ends.push(c);
            ids.push(t.admit(None, s, t0, &lim).unwrap());
        }
        assert!(t.claim(ids[0], ip("203.0.113.1"), &lim));
        assert!(t.claim(ids[1], ip("203.0.113.1"), &lim));
        // the third of one visitor takes the place of the first of that visitor, which is idle
        assert!(t.claim(ids[2], ip("203.0.113.1"), &lim));
        assert_eq!(t.held_by(ip("203.0.113.1")), 2);
        assert!(!t.slots.contains_key(&ids[0]));
        // another visitor is unaffected
        assert!(t.claim(ids[3], ip("203.0.113.2"), &lim));
        // nothing idle to give up: refused
        t.set_phase(ids[1], Phase::Busy, Instant::now());
        t.set_phase(ids[2], Phase::Busy, Instant::now());
        assert!(!t.claim(ids[4], ip("203.0.113.1"), &lim));
        assert_eq!(t.held_by(ip("203.0.113.1")), 2);
    }

    #[test]
    fn an_ipv4_mapped_address_has_the_slot_of_its_ipv4_address() {
        assert_eq!(slot_of(ip("::ffff:203.0.113.7")), ip("203.0.113.7"));
        assert_eq!(slot_of(ip("2001:db8:1:2::1")), ip("2001:db8:1:2::"));
    }

    #[test]
    fn the_slot_is_given_back_on_every_way_out() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let lim = NetLimits::default();
        let t = Arc::new(Mutex::new(Conns::default()));
        let mut ends = Vec::new();
        let mut take = || {
            let (s, c) = pair(&l);
            ends.push(c);
            let id = t
                .lock()
                .unwrap()
                .admit(Some(ip("203.0.113.1")), s, Instant::now(), &lim)
                .unwrap();
            SlotGuard { conns: t.clone(), id }
        };
        // the thread ends normally, or panics
        let g = take();
        std::thread::spawn(move || drop(g)).join().unwrap();
        assert!(t.lock().unwrap().slots.is_empty());
        let g = take();
        let r = std::thread::spawn(move || {
            let _g = g;
            panic!("serve failed");
        })
        .join();
        assert!(r.is_err());
        assert!(t.lock().unwrap().slots.is_empty());
        // it was evicted first: releasing it again is harmless
        let g = take();
        t.lock().unwrap().evict(None, None);
        drop(g);
        assert!(t.lock().unwrap().slots.is_empty());
    }

    #[test]
    fn a_request_still_arriving_can_give_way_but_one_being_answered_cannot() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let lim = NetLimits { conn_max: 4, ..NetLimits::default() };
        let mut t = Conns::default();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut ends = Vec::new();
        let mut ids = Vec::new();
        for i in 0..4u8 {
            let (s, c) = pair(&l);
            ends.push(c);
            ids.push(t.admit(Some(ip(&format!("203.0.113.{i}"))), s, t0, &lim).unwrap());
        }
        // one sent its first byte (head), one is in its body, one is being answered, one idle
        assert!(t.set_phase(ids[0], Phase::Head, at(5)));
        assert!(t.set_phase(ids[1], Phase::Body, at(1)));
        assert!(t.set_phase(ids[2], Phase::Busy, at(0)));
        assert!(t.evict(None, None));
        assert!(!t.slots.contains_key(&ids[3]), "the idle one first");
        assert!(t.evict(None, None));
        assert!(!t.slots.contains_key(&ids[0]), "then the head");
        assert!(t.evict(None, None));
        assert!(!t.slots.contains_key(&ids[1]), "then the body");
        assert!(!t.evict(None, None));
        assert!(t.slots.contains_key(&ids[2]));
    }

    #[test]
    fn a_visitor_of_a_named_proxy_cannot_use_the_slots_kept_for_new_addresses() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let lim = NetLimits { conn_max: 16, conn_per_addr: 16, ..NetLimits::default() };
        let mut t = Conns::default();
        let t0 = Instant::now();
        let mut ends = Vec::new();
        let mut add = |t: &mut Conns| {
            let (s, c) = pair(&l);
            ends.push(c);
            t.admit(None, s, t0, &lim).unwrap()
        };
        let ids: Vec<u64> = (0..11).map(|_| add(&mut t)).collect();
        for &i in &ids {
            t.set_phase(i, Phase::Busy, t0);
            assert!(t.claim(i, ip("203.0.113.1"), &lim));
        }
        // 4 of 16 are kept: with 12 open, a visitor that holds some is refused when none can give way
        let more = add(&mut t);
        t.set_phase(more, Phase::Busy, t0);
        assert!(!t.claim(more, ip("203.0.113.1"), &lim));
        // another visitor's first connection is welcome
        assert!(t.claim(more, ip("203.0.113.2"), &lim));
    }

    #[test]
    fn a_connection_that_already_counts_for_a_visitor_is_claimed_again_near_a_full_table() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let lim = NetLimits { conn_max: 16, conn_per_addr: 16, ..NetLimits::default() };
        let mut t = Conns::default();
        let t0 = Instant::now();
        let mut ends = Vec::new();
        let mut ids = Vec::new();
        for n in 0..13 {
            let (s, c) = pair(&l);
            ends.push(c);
            ids.push(t.admit(None, s, t0, &lim).unwrap());
            // the first ones are claimed while there is room
            if n < 3 {
                assert!(t.claim(ids[n], ip("203.0.113.1"), &lim));
            }
        }
        for &i in &ids {
            t.set_phase(i, Phase::Busy, t0);
        }
        // 13 of 16 open: only the slots kept for new addresses are free; the visitor's own
        // connections are claimed again by each request, and nobody is closed for it
        for _ in 0..3 {
            for &i in &ids[..3] {
                assert!(t.claim(i, ip("203.0.113.1"), &lim));
            }
        }
        assert_eq!(t.slots.len(), 13);
        // a connection of another owner that would join them is held to the reserve
        assert!(!t.claim(ids[5], ip("203.0.113.1"), &lim));
    }

    #[test]
    fn counts_tracks_open_slots_and_distinct_owners() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let lim = NetLimits::default();
        let mut t = Conns::default();
        let t0 = Instant::now();
        let mut ends = Vec::new();
        assert_eq!(t.counts(), (0, 0));

        // two sockets from one address: 2 open_conns, 1 open_addrs
        let (s1, c1) = pair(&l);
        let (s2, c2) = pair(&l);
        ends.extend([c1, c2]);
        let id1 = t.admit(Some(ip("203.0.113.1")), s1, t0, &lim).unwrap();
        let id2 = t.admit(Some(ip("203.0.113.1")), s2, t0, &lim).unwrap();
        assert_eq!(t.counts(), (2, 1));

        // an unclaimed proxy socket counts as an open connection but not an owner yet
        let (s3, c3) = pair(&l);
        ends.push(c3);
        let id3 = t.admit(None, s3, t0, &lim).unwrap();
        assert_eq!(t.counts(), (3, 1));

        // claiming it for a new visitor raises open_addrs
        assert!(t.claim(id3, slot_of(ip("2001:db8:1:2::99")), &lim));
        assert_eq!(t.counts(), (3, 2));

        // another address in the same IPv6 /64 shares that owner
        let (s4, c4) = pair(&l);
        ends.push(c4);
        let id4 = t.admit(Some(slot_of(ip("2001:db8:1:2::1"))), s4, t0, &lim).unwrap();
        assert_eq!(t.counts(), (4, 2));

        // IPv4-mapped IPv6 maps to the same owner as plain IPv4
        assert_eq!(slot_of(ip("::ffff:203.0.113.1")), ip("203.0.113.1"));

        for id in [id1, id2, id3, id4] {
            t.release(id);
        }
        assert_eq!(t.counts(), (0, 0));
    }
}

#[cfg(test)]
mod net_metrics_tests {
    use super::*;

    fn snap(p2p: usize, api: usize, pool: usize) -> NetSnapshot {
        NetSnapshot {
            p2p,
            api,
            pool,
            refused_too_many: 0,
            refused_busy: 0,
            refused_banned: 0,
        }
    }

    #[test]
    fn inbound_window_expires_stale_addresses_and_refresh_keeps_active() {
        let m = NetMetrics::new(64);
        m.record_inbound_at("/p2p/info", "198.51.100.1", 0.0);
        m.record_inbound_at("/p2p/headers", "198.51.100.2", 100.0);
        m.record_inbound_at("/api/status", "203.0.113.10", 50.0);
        m.record_inbound_at("/pool/stats", "203.0.113.20", 200.0);
        // /local/ calls never inflate inbound counts
        m.record_inbound_at("/local/status", "127.0.0.1", 200.0);
        assert_eq!(m.snapshot_at(200.0), snap(2, 1, 1));

        // refresh 198.51.100.1 at t=250 so it outlives the original t=0 mark
        m.record_inbound_at("/p2p/peers", "198.51.100.1", 250.0);
        // exact boundary for t=50 api entry (350.0 - 50.0 == 300.0) stays alive
        assert_eq!(m.snapshot_at(350.0), snap(2, 1, 1));
        // just past t=50 + 300: api entry expires, both p2p entries stay
        assert_eq!(m.snapshot_at(350.1), snap(2, 0, 1));
        // just past t=100 + 300: 198.51.100.2 expires, refreshed 198.51.100.1 stays
        assert_eq!(m.snapshot_at(400.1), snap(1, 0, 1));
        // past t=250 + 300: all expired (exercises full-clear fast path)
        assert_eq!(m.snapshot_at(550.1), snap(0, 0, 0));
    }

    #[test]
    fn inbound_collapses_ipv6_slash64_and_ipv4_mapped_ipv6() {
        let m = NetMetrics::new(64);
        m.record_inbound_at("/api/status", "2001:db8:1:2::1", 1.0);
        m.record_inbound_at("/api/status", "2001:db8:1:2::cafe", 2.0);
        m.record_inbound_at("/api/status", "2001:db8:1:3::1", 3.0);
        m.record_inbound_at("/p2p/info", "203.0.113.5", 4.0);
        m.record_inbound_at("/p2p/info", "::ffff:203.0.113.5", 5.0);
        assert_eq!(m.snapshot_at(10.0), snap(1, 2, 0));
    }

    #[test]
    fn inbound_table_is_strictly_bounded_and_evicts_lru() {
        let m = NetMetrics::new(3);
        m.record_inbound_at("/api/status", "198.51.100.1", 1.0); // A
        m.record_inbound_at("/api/status", "198.51.100.2", 2.0); // B
        m.record_inbound_at("/api/status", "198.51.100.3", 3.0); // C
        // refresh A so B becomes least-recently-seen
        m.record_inbound_at("/api/status", "198.51.100.1", 4.0); // A refreshed
        // inserting D must evict B, keeping C (3.0), A (4.0), D (5.0)
        m.record_inbound_at("/api/status", "198.51.100.4", 5.0); // D
        assert_eq!(m.snapshot_at(10.0).api, 3);
        // past B's expiry (302.0) but before C's (303.0): still 3 because B was evicted
        assert_eq!(m.snapshot_at(302.5).api, 3);
        // past C's expiry (303.0): drops to 2 (A and D)
        assert_eq!(m.snapshot_at(303.5).api, 2);
        // past A's expiry (304.0): drops to 1 (D)
        assert_eq!(m.snapshot_at(304.5).api, 1);
        // past D's expiry (305.0): drops to 0
        assert_eq!(m.snapshot_at(305.5).api, 0);

        // zero cap never panics or stores entries
        let z = NetMetrics::new(0);
        z.record_inbound_at("/api/status", "198.51.100.1", 1.0);
        assert_eq!(z.snapshot_at(1.0), snap(0, 0, 0));
    }

    #[test]
    fn record_prunes_in_bounded_batches_and_snapshot_returns_exact_count() {
        let m = NetMetrics::new(256);
        for i in 1..=150u16 {
            m.record_inbound_at("/p2p/info", &format!("198.51.100.{i}"), 1.0);
        }
        // after the 300s window expires, one record() removes at most PRUNE_BATCH stale entries
        // rather than sweeping the whole table, while snapshot_at() still reports the exact count (1)
        m.record_inbound_at("/p2p/info", "203.0.113.1", 400.0);
        {
            let g = m.p2p.lock().unwrap();
            assert_eq!(g.by_addr.len(), 150 - PRUNE_BATCH + 1);
            assert_eq!(g.by_seq.len(), g.by_addr.len());
        }
        assert_eq!(m.snapshot_at(400.0).p2p, 1);
        // once the remaining entry also expires, the all-expired fast path clears both maps
        assert_eq!(m.snapshot_at(800.0).p2p, 0);
        {
            let g = m.p2p.lock().unwrap();
            assert!(g.by_addr.is_empty() && g.by_seq.is_empty());
        }
    }
}

#[cfg(test)]
mod head_tests {
    use super::*;
    use crate::net::limits::NetLimits;

    /// What the search says after each step: the end of the head, or the status and words of a refusal.
    fn said(r: Result<Option<usize>, Stage>) -> Result<Option<usize>, (u16, String)> {
        r.map_err(|e| match e {
            Stage::Fail(status, _, detail) => (status, detail),
            _ => unreachable!("the search only refuses"),
        })
    }

    /// The head in pieces of `n` bytes, up to the first answer.
    fn in_pieces(head: &[u8], n: usize, lim: &NetLimits) -> Result<Option<usize>, (u16, String)> {
        let mut search = HeadSearch::default();
        for end in (n..head.len()).step_by(n).chain([head.len()]) {
            let r = said(search.step(&head[..end], lim));
            if !matches!(r, Ok(None)) {
                return r;
            }
        }
        Ok(None)
    }

    #[test]
    fn a_head_gives_the_same_answer_in_one_piece_or_many() {
        let lim = NetLimits { request_line_max: 40, header_line_max: 30, header_lines_max: 3, ..NetLimits::default() };
        let bare = || Err((400, "bare line ending".to_string()));
        for (head, want) in [
            (&b"GET / HTTP/1.1\r\n\r\n"[..], Ok(Some(14))),
            (b"GET / HTTP/1.1\r\nHost: a\r\n\r\n", Ok(Some(23))),
            (b"GET / HTTP/1.1\r\nHost: a\r\n", Ok(None)),
            (b"GET / HTTP/1.1\r\nHost: a\r\n\r", Ok(None)),
            (b"GET / HTTP/1.1\nHost: a\r\n\r\n", Ok(Some(22))), // the parser refuses the bare ending
            (b"GET / HTTP/1.1\n\n", bare()),
            (b"GET / HTTP/1.1\r\nHost: a\n\n", bare()),
            (b"GET / HTTP/1.1\r\nHost: a\r\n\n", bare()),
            (b"GET / HTTP/1.1\r\nHost: a\n\r\n", bare()),
            (&[b'a'; 41], Err((413, "request line too long".to_string()))),
            (&[b'a'; 40], Ok(None)),
        ] {
            for n in 1..=head.len() {
                assert_eq!(in_pieces(head, n, &lim), want, "{:?} in pieces of {n}", String::from_utf8_lossy(head));
            }
        }
        let long = [&b"GET / HTTP/1.1\r\n"[..], &[b'a'; 200]].concat();
        for n in [1, 2, 3, 7, 150, long.len()] {
            assert_eq!(in_pieces(&long, n, &lim), Err((413, "headers too long".into())), "in pieces of {n}");
        }
    }

    #[test]
    fn a_second_request_behind_the_first_is_found_at_once() {
        let both = b"GET /a HTTP/1.1\r\n\r\nGET /b HTTP/1.1\r\nHost: a\r\n\r\n";
        let end = said(HeadSearch::default().step(both, &NetLimits::default())).unwrap().unwrap();
        assert_eq!(&both[..end], b"GET /a HTTP/1.1");
        let rest = &both[end + 4..];
        let end = said(HeadSearch::default().step(rest, &NetLimits::default())).unwrap().unwrap();
        assert_eq!(&rest[..end], b"GET /b HTTP/1.1\r\nHost: a");
    }

    /// A step must not cost more because much is already there. The bound is some hundred times what it takes.
    #[test]
    fn one_more_byte_costs_the_same_however_long_the_head_is() {
        let lim = NetLimits::default();
        let mut head = b"GET / HTTP/1.1\r\n".to_vec();
        while head.len() < 120_000 {
            head.extend_from_slice(b"X-Pad: ");
            head.extend_from_slice(&[b'a'; 1_000]);
            head.extend_from_slice(b"\r\n");
        }
        let mut search = HeadSearch::default();
        assert_eq!(said(search.step(&head, &lim)), Ok(None));
        let t = Instant::now();
        for _ in 0..8_000 {
            head.push(b'a');
            assert_eq!(said(search.step(&head, &lim)), Ok(None));
        }
        assert!(t.elapsed() < Duration::from_millis(500), "8000 steps took {:?}", t.elapsed());
    }
}
