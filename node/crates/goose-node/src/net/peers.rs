//! The peers a node knows, their points, and whom to ask (brief: "Peers and sync"; net/peers.py).
//!
//! At most PEERS_OUT peers are asked (outgoing). The ones the operator named come first and are
//! always kept; the rest are filled up from `peers` answers. A peer that fails PEER_FAILS times in a
//! row or reaches PEER_POINTS points is replaced. The last operator-named peer is never dropped for
//! being slow or unreachable, only for being on another chain.
//!
//! Every peer lives in one table under one lock and is named by its URL; nothing outside holds a
//! reference to a peer.

use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Instant;

use indexmap::IndexMap;
use goose_rules::bigint::U512;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};

use super::client::{canonical_host, canonical_ip, is_public_str};
use super::limits::NetLimits;
use super::wire;

const DAY: f64 = 24.0 * 3600.0;
const ANNOUNCE_COOLDOWN_MAX: usize = 4096;
const PROBE_QUEUE_MAX: usize = 64;
const ANNOUNCE_GLOBAL_BURST: f64 = 16.0;
const ANNOUNCE_GLOBAL_RATE: f64 = 2.0;

/// Canonical `(scheme, normalized_host, port)` key used for deduplication and self-address filtering.
pub fn canonical_peer_key(scheme: &str, host: &str, port: u16) -> (String, String, u16) {
    (scheme.to_ascii_lowercase(), canonical_host(host), port)
}

/// Cooldown identity key: exact IPv4 address or IPv6 `/64` prefix.
fn announce_cooldown_key(ip: IpAddr) -> String {
    match canonical_ip(ip) {
        IpAddr::V4(a) => format!("v4:{a}"),
        IpAddr::V6(a) => {
            let s = a.segments();
            format!("v6:{:x}:{:x}:{:x}:{:x}", s[0], s[1], s[2], s[3])
        }
    }
}

/// Network-prefix key for Sybil accounting: IPv4 `/24` or IPv6 `/64`.
fn announce_prefix_key(ip: IpAddr) -> String {
    match canonical_ip(ip) {
        IpAddr::V4(a) => {
            let o = a.octets();
            format!("v4:{}.{}.{}", o[0], o[1], o[2])
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            format!("v6:{:x}:{:x}:{:x}:{:x}", s[0], s[1], s[2], s[3])
        }
    }
}

/// Maximum verified announced peers admitted per network prefix in strict mode.
fn announce_prefix_known_cap(ip: IpAddr) -> usize {
    match canonical_ip(ip) {
        IpAddr::V4(_) => 4,
        IpAddr::V6(_) => 2,
    }
}

/// Maximum announcements accepted per cooldown window from one network prefix in strict mode.
fn announce_prefix_window_cap(ip: IpAddr) -> usize {
    match canonical_ip(ip) {
        IpAddr::V4(_) => 4,
        IpAddr::V6(_) => 1,
    }
}

/// Self-announced candidate waiting in the separate probe queue (never enters `known` until verified).
#[derive(Clone, Debug)]
pub struct PendingProbe {
    pub url: String,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub caller_ip: IpAddr,
    pub public_only: bool,
}

/// Outcome of `POST /p2p/peers` admission checks (all non-blocking, zero DNS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnounceAdmission {
    Queued,
    AlreadyFresh,
    RateLimited,
    Busy,
}
/// The port a node of a goosecoin-3 network listens on, and expects its peers on: always allowed for a
/// learned address (06 §1 policy constants: node policy, not a chain rule).
pub const TEST_PORT: u16 = 8470;
/// The port of goosecoin-main and its rehearsal network (g, 2026-12-07: the main chain gets a port of its
/// own, so that a server or script set up for the test chain never talks to it by mistake). 8475 to 8499
/// are unassigned in the IANA port registry (checked 2026-12-08).
pub const MAIN_PORT: u16 = 8475;

/// The default port of a network (06 §1 policy constants): [`MAIN_PORT`] for goosecoin-main and its
/// rehearsal network, [`TEST_PORT`] for every other.
pub fn default_port(net_id: &str) -> u16 {
    if goose_rules::params::has_main_values(net_id) {
        MAIN_PORT
    } else {
        TEST_PORT
    }
}

/// A number below `n` (n > 0), from the system's random source.
fn rand_below(n: usize) -> usize {
    let mut b = [0u8; 8];
    if SystemRandom::new().fill(&mut b).is_err() {
        return 0;
    }
    (u64::from_le_bytes(b) % n as u64) as usize
}

#[derive(Clone)]
pub struct News {
    pub kind: &'static str,
    pub payload: Vec<u8>,
}

pub struct Peer {
    pub url: String,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub named: bool,
    pub ip: Option<String>,
    pub fails: u32,
    pub points: u32,
    pub last_ok: Option<f64>,
    /// height, work, tip as the peer stated them last (decimal, decimal, hex)
    pub info: Option<(String, String, String)>,
    /// the same height and work as numbers, for judging whether we are behind this peer
    pub claim: Option<(u64, U512)>,
    pub next_poll: f64,
    pub busy: bool,
    pub news: VecDeque<News>,
    pub news_bytes: usize,
    pub other_chain: bool,
    /// told to the core with peer_connected
    pub connected: bool,
    pub first_seen: f64,
    /// polls in a row that claimed more work and gave no headers for it
    pub empty: u32,
    /// polls that stated more work, gave nothing new and ended in an error while catching up, since the peer
    /// last backed what it states
    pub unbacked: u32,
    /// new headers and new blocks it gave in this poll
    pub gave: (u64, u64),
    /// the peer that told us this address (learned peers only)
    pub source: Option<String>,
    /// resting after failures: not asked again before this time (0: not resting)
    pub retry_at: f64,
    /// it had not answered yet when it was picked to be asked
    pub picked_unproven: bool,
    /// when it was picked to be asked
    pub picked_at: f64,
    /// resting after failures and not asked since
    pub resting: bool,
    /// earliest `mono` time when we may next announce our `--advertise` URL to this peer (`None`: immediately)
    pub announce_next: Option<f64>,
    /// true when this peer answered 404/405 (or 400 method not allowed) to `POST /p2p/peers`
    pub announce_unsupported: bool,
}

impl Peer {
    fn new(url: &str, named: bool, parsed: (String, String, u16), now: f64) -> Peer {
        Peer {
            url: url.to_string(),
            scheme: parsed.0,
            host: parsed.1,
            port: parsed.2,
            named,
            ip: None,
            fails: 0,
            points: 0,
            last_ok: None,
            info: None,
            claim: None,
            next_poll: now,
            busy: false,
            news: VecDeque::new(),
            news_bytes: 0,
            other_chain: false,
            connected: false,
            first_seen: now,
            empty: 0,
            unbacked: 0,
            gave: (0, 0),
            source: None,
            retry_at: 0.0,
            picked_unproven: false,
            picked_at: 0.0,
            resting: false,
            announce_next: None,
            announce_unsupported: false,
        }
    }

    /// Has answered on our chain at least once.
    fn proven(&self) -> bool {
        self.last_ok.is_some()
    }

    /// The machine it is on: its address once reached, else its host name.
    fn ip_key(&self) -> &str {
        self.ip.as_deref().unwrap_or(&self.host)
    }

    /// Its network: the /16 of an IPv4 address, the /64 of an IPv6 one (else the host name).
    fn net_key(&self) -> String {
        match self.ip_key().parse::<IpAddr>() {
            Ok(IpAddr::V4(a)) => format!("{}.{}", a.octets()[0], a.octets()[1]),
            Ok(IpAddr::V6(a)) => match a.to_ipv4_mapped() {
                Some(v4) => format!("{}.{}", v4.octets()[0], v4.octets()[1]),
                None => a.segments()[..4].iter().map(|x| format!("{x:x}")).collect::<Vec<_>>().join(":"),
            },
            Err(_) => self.host.clone(),
        }
    }

    /// Learned addresses must resolve to a public address; named ones are the operator's.
    pub fn public_only(&self, allow_private: bool) -> bool {
        !self.named && !allow_private
    }
}

/// What a task needs to reach a peer, copied out of the table.
#[derive(Clone)]
pub struct Target {
    pub url: String,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub public_only: bool,
}

struct Inner {
    /// url -> Peer, every one we may try (bounded)
    known: IndexMap<String, Peer>,
    /// urls, at most PEERS_OUT, the ones asked
    active: Vec<String>,
    /// urls dropped (until when), so that they are not learned again at once
    removed: IndexMap<String, f64>,
    rng: u64,
    /// asked peers that a returning peer took the place of (the sync lets the core know)
    evicted: Vec<String>,
    t0: Instant,
    /// learned peers are held to one asked peer for each address (off when private addresses are allowed)
    strict: bool,
    /// canonical `(scheme, normalized_host, port)` of this node's own advertised URL (never dialed or gossiped)
    self_addr: Option<(String, String, u16)>,
    /// global announce admission token bucket (independent of caller IP)
    announce_tokens: f64,
    announce_refill_at: f64,
    /// per-caller-IP (IPv4 `/32` or IPv6 `/64`) cooldown timestamps (`mono`) for `POST /p2p/peers`
    announce_cooldown: IndexMap<String, f64>,
    /// per-IPv4-`/24` sliding window of announcement expiry timestamps (`mono`) in strict mode
    announce_prefix_window: IndexMap<String, VecDeque<f64>>,
    /// separate queue of unverified announced candidates awaiting async DNS + pinned `/p2p/info` probe
    pending_probes: VecDeque<PendingProbe>,
    /// canonical keys of probes currently running on dedicated probe workers
    in_flight_probes: IndexMap<(String, String, u16), PendingProbe>,
}

pub struct Peers {
    lim: NetLimits,
    t0: Instant,
    allow_private: bool,
    /// the wall clock of the node (with its offset), for `seen` in /local/status
    now_fn: fn(i64) -> i64,
    offset: i64,
    /// the port of this network ([`default_port`]); peers on another port count against
    /// `ports_per_host` in strict mode
    default_port: u16,
    g: Mutex<Inner>,
}

fn unix_now(offset: i64) -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + offset
}

impl Inner {
    fn is_self(&self, scheme: &str, host: &str, port: u16) -> bool {
        self.self_addr
            .as_ref()
            .is_some_and(|k| *k == canonical_peer_key(scheme, host, port))
    }

    fn fill(&mut self, want: usize) {
        let known = &self.known;
        self.active.retain(|u| known.contains_key(u));
        let now = self.t0.elapsed().as_secs_f64();
        while self.active.len() < want {
            let asked: Vec<&Peer> = self.active.iter().filter_map(|u| self.known.get(u)).collect();
            // best first: operator-named, then ones that answered, then those whose network holds the
            // fewest asked peers, then the fewest points and failures, then the oldest
            let best = self
                .known
                .values()
                .filter(|p| {
                    !self.active.contains(&p.url)
                        && !p.other_chain
                        && !self.is_self(&p.scheme, &p.host, p.port)
                        && p.retry_at <= now
                })
                .filter(|p| p.named || !self.strict || !asked.iter().any(|q| q.ip_key() == p.ip_key()))
                .min_by(|a, b| {
                    let crowd = |p: &Peer| asked.iter().filter(|q| q.net_key() == p.net_key()).count();
                    (!a.named, !a.proven(), crowd(a), a.points, a.fails)
                        .cmp(&(!b.named, !b.proven(), crowd(b), b.points, b.fails))
                        .then(a.first_seen.partial_cmp(&b.first_seen).unwrap_or(std::cmp::Ordering::Equal))
                })
                .map(|p| p.url.clone());
            match best {
                Some(u) => {
                    let p = self.known.get_mut(&u).unwrap();
                    p.picked_unproven = !p.proven();
                    p.picked_at = now;
                    p.resting = false;
                    self.active.push(u);
                }
                None => break,
            }
        }
        self.make_room(now);
    }

    /// A peer that answered lately, failed and has rested takes the place of a learned peer that had
    /// not answered when it was picked (the stranger picked last), once, so that strangers cannot
    /// keep the slots for good. A peer that is in the middle of a task is not pushed out.
    fn make_room(&mut self, now: f64) {
        let mut back: Vec<&Peer> = self
            .known
            .values()
            .filter(|p| p.resting && p.retry_at <= now && !self.active.contains(&p.url))
            .filter(|p| !p.named && !p.other_chain && p.last_ok.is_some_and(|t| now - t <= DAY))
            .collect();
        back.sort_by(|a, b| {
            (a.points, a.fails)
                .cmp(&(b.points, b.fails))
                .then(a.first_seen.partial_cmp(&b.first_seen).unwrap_or(std::cmp::Ordering::Equal))
        });
        let back: Vec<String> = back.into_iter().map(|p| p.url.clone()).collect();
        for b in back {
            // the stranger that never answered first, then the one picked last
            let victim = self
                .active
                .iter()
                .filter_map(|u| self.known.get(u))
                .filter(|p| !p.named && p.picked_unproven && !p.busy)
                .max_by(|x, y| {
                    (!x.proven(), x.picked_at)
                        .partial_cmp(&(!y.proven(), y.picked_at))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|p| p.url.clone());
            let Some(victim) = victim else { return };
            let ip = self.known[&b].ip_key().to_string();
            if self.strict && self.active.iter().filter(|u| **u != victim).any(|u| self.known[u].ip_key() == ip) {
                continue;
            }
            let Some(i) = self.active.iter().position(|u| *u == victim) else { return };
            self.active[i] = b.clone();
            let p = self.known.get_mut(&b).unwrap();
            p.resting = false;
            p.picked_unproven = false;
            p.picked_at = now;
            self.known.get_mut(&victim).unwrap().picked_unproven = false;
            self.evicted.push(victim);
        }
    }

    fn last_named(&self, url: &str) -> bool {
        let p = &self.known[url];
        p.named && !self.known.values().any(|q| q.named && q.url != url && !q.other_chain)
    }

    fn drop_peer(&mut self, url: &str, lim: &NetLimits) {
        self.active.retain(|u| u != url);
        let (named, other) = match self.known.get(url) {
            Some(p) => (p.named, p.other_chain),
            None => return,
        };
        if !named || other {
            self.known.shift_remove(url);
        }
        if !named {
            let now = self.t0.elapsed().as_secs_f64();
            // a peer on another chain is not wanted back for a long time
            let wait = if other { lim.peer_other_chain_seconds } else { lim.peer_retry_seconds };
            self.removed.insert(url.to_string(), now + wait);
            while self.removed.len() > 1024 {
                self.removed.shift_remove_index(0);
            }
        } else if let Some(p) = self.known.get_mut(url) {
            p.fails = 0;
            if !other {
                p.points = 0;
            }
        }
        self.fill(lim.peers_out);
    }

    fn maybe_drop(&mut self, url: &str, lim: &NetLimits) -> bool {
        let Some(p) = self.known.get(url) else { return false };
        if p.fails < lim.peer_fails && p.points < lim.peer_points {
            return false;
        }
        if self.last_named(url) {
            return false; // never the last named peer, for being slow or bad
        }
        if !p.named
            && p.last_ok.is_some_and(|t| self.t0.elapsed().as_secs_f64() - t <= DAY)
            && p.points < lim.peer_points
        {
            // one that answered before is only resting after failures: it stays known, out of the
            // asked set for a while, and comes back before any stranger
            let now = self.t0.elapsed().as_secs_f64();
            let p = self.known.get_mut(url).unwrap();
            p.fails = 0;
            p.retry_at = now + lim.peer_rest_seconds;
            p.resting = true;
            self.active.retain(|u| u != url);
            self.fill(lim.peers_out);
            return true;
        }
        self.drop_peer(url, lim);
        true
    }

    fn random(&mut self) -> f64 {
        // xorshift64*: only to spread the polls of peers over time
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64
    }
}

impl Peers {
    pub fn new(lim: NetLimits, allow_private: bool, offset: i64) -> Peers {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1)
            | 1;
        let t0 = Instant::now();
        Peers {
            lim,
            t0,
            allow_private,
            now_fn: unix_now,
            offset,
            default_port: TEST_PORT,
            g: Mutex::new(Inner {
                known: IndexMap::new(),
                active: Vec::new(),
                removed: IndexMap::new(),
                rng: seed,
                evicted: Vec::new(),
                t0,
                strict: !allow_private,
                self_addr: None,
                announce_tokens: ANNOUNCE_GLOBAL_BURST,
                announce_refill_at: 0.0,
                announce_cooldown: IndexMap::new(),
                announce_prefix_window: IndexMap::new(),
                pending_probes: VecDeque::new(),
                in_flight_probes: IndexMap::new(),
            }),
        }
    }

    /// Record this node's own advertised address so it never learns, dials, or re-gossips itself.
    /// Purges any matching peer from `known`, `active`, and `pending_probes` regardless of `named`.
    pub fn set_self_url(&self, url: Option<&str>) {
        let parsed = url.and_then(wire::peer_address).map(|(s, h, p)| canonical_peer_key(&s, &h, p));
        let mut g = self.g.lock().unwrap();
        g.self_addr = parsed;
        if let Some(ref self_key) = g.self_addr.clone() {
            let self_urls: Vec<String> = g
                .known
                .values()
                .filter(|q| canonical_peer_key(&q.scheme, &q.host, q.port) == *self_key)
                .map(|q| q.url.clone())
                .collect();
            for u in self_urls {
                g.active.retain(|a| a != &u);
                g.known.shift_remove(&u);
            }
            g.pending_probes
                .retain(|p| canonical_peer_key(&p.scheme, &p.host, p.port) != *self_key);
            g.fill(self.lim.peers_out);
        }
    }

    /// The same peers for a network whose default port is `port` ([`default_port`]).
    pub fn with_default_port(mut self, port: u16) -> Peers {
        self.default_port = port;
        self
    }

    /// The port of this network: always allowed for a learned address, every other port counts against
    /// `ports_per_host` in strict mode.
    pub fn default_port(&self) -> u16 {
        self.default_port
    }

    pub fn mono(&self) -> f64 {
        self.t0.elapsed().as_secs_f64()
    }

    pub fn random(&self) -> f64 {
        self.g.lock().unwrap().random()
    }

    // ------------------------------------------------------------ adding
    pub fn add_named(&self, url: &str) -> Result<(), String> {
        let parsed = wire::peer_address(url).ok_or_else(|| format!("not a peer address: {url:?}"))?;
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        if g.is_self(&parsed.0, &parsed.1, parsed.2) {
            return Err("cannot add own advertised address as a peer".into());
        }
        match g.known.get_mut(url) {
            Some(p) => p.named = true,
            None => {
                g.known.insert(url.to_string(), Peer::new(url, true, parsed, now));
            }
        }
        g.fill(self.lim.peers_out);
        Ok(())
    }

    /// An address kept from an earlier run: a candidate like a learned one, not a named one.
    pub fn add_saved(&self, url: &str) -> bool {
        let Some(parsed) = wire::peer_address(url) else { return false };
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        if g.is_self(&parsed.0, &parsed.1, parsed.2) {
            return false;
        }
        let key = canonical_peer_key(&parsed.0, &parsed.1, parsed.2);
        if g.known.contains_key(url)
            || g.known.values().any(|q| canonical_peer_key(&q.scheme, &q.host, q.port) == key)
            || g.known.len() >= self.lim.peers_known
        {
            return false;
        }
        let mut p = Peer::new(url, false, parsed, now);
        p.source = Some("saved".to_string());
        g.known.insert(url.to_string(), p);
        g.fill(self.lim.peers_out);
        true
    }

    /// From a `peers` answer of the peer `source`. Returns true if it is a new candidate.
    /// A source teaches only a few at a time, a host only a few ports, and an address that never
    /// answered cannot push out one that did.
    pub fn learn(&self, url: &str, source: &str) -> bool {
        let Some(parsed) = wire::peer_address(url) else { return false };
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        if g.is_self(&parsed.0, &parsed.1, parsed.2) {
            return false;
        }
        let key = canonical_peer_key(&parsed.0, &parsed.1, parsed.2);
        if g.known.contains_key(url)
            || g.known.values().any(|q| canonical_peer_key(&q.scheme, &q.host, q.port) == key)
        {
            return false;
        }
        if g.removed.iter().any(|(u, until)| {
            now < *until
                && (u == url
                    || wire::peer_address(u)
                        .is_some_and(|(s, h, p)| canonical_peer_key(&s, &h, p) == key))
        }) {
            return false;
        }
        let taught = g.known.values().filter(|q| q.source.as_deref() == Some(source)).count();
        if taught >= self.lim.peers_per_source {
            return false;
        }
        if g.strict && parsed.2 != self.default_port {
            // the same host by name, or by the address it was reached at
            let mut ips: Vec<String> =
                g.known.values().filter(|q| q.host == parsed.1).filter_map(|q| q.ip.clone()).collect();
            if parsed.1.parse::<IpAddr>().is_ok() {
                ips.push(parsed.1.clone());
            }
            let ports = g
                .known
                .values()
                .filter(|q| !q.named && q.port != self.default_port)
                .filter(|q| q.host == parsed.1 || q.ip.as_ref().is_some_and(|i| ips.contains(i)))
                .count();
            if ports >= self.lim.ports_per_host {
                return false;
            }
        }
        if g.known.len() >= self.lim.peers_known {
            // a victim: not named, not asked, and not one that answered lately
            let victims: Vec<String> = g
                .known
                .values()
                .filter(|q| !q.named && !g.active.contains(&q.url) && q.last_ok.is_none_or(|t| now - t > DAY))
                .map(|q| q.url.clone())
                .collect();
            if victims.is_empty() {
                return false;
            }
            let v = &victims[rand_below(victims.len())];
            g.known.shift_remove(v);
        }
        g.removed.shift_remove(url);
        let mut p = Peer::new(url, false, parsed, now);
        p.source = Some(source.to_string());
        g.known.insert(url.to_string(), p);
        g.fill(self.lim.peers_out);
        true
    }

    /// Non-blocking admission check for `POST /p2p/peers`. Never performs DNS and never inserts into
    /// `known` or evicts existing peers; accepted candidates go into the bounded separate probe queue.
    pub fn enqueue_announce(
        &self,
        url: &str,
        caller_ip: IpAddr,
        fresh_secs: f64,
        cooldown: f64,
    ) -> AnnounceAdmission {
        let Some((scheme, host, port)) = wire::peer_address(url) else {
            return AnnounceAdmission::Busy;
        };
        let key = canonical_peer_key(&scheme, &host, port);
        let caller_ip = canonical_ip(caller_ip);
        let now = self.mono();
        let cd_key = announce_cooldown_key(caller_ip);
        let pfx_key = announce_prefix_key(caller_ip);
        let pfx_src = format!("announce:{pfx_key}");
        let mut g = self.g.lock().unwrap();

        if g.is_self(&scheme, &host, port) {
            return AnnounceAdmission::AlreadyFresh;
        }
        if g.removed.iter().any(|(u, until)| {
            now < *until
                && (u == url
                    || wire::peer_address(u)
                        .is_some_and(|(s, h, p)| canonical_peer_key(&s, &h, p) == key))
        }) {
            return AnnounceAdmission::AlreadyFresh;
        }
        let mut is_refresh = false;
        if let Some(existing) = g
            .known
            .values()
            .find(|q| canonical_peer_key(&q.scheme, &q.host, q.port) == key)
        {
            if existing.named
                || g.active.contains(&existing.url)
                || existing.other_chain
                || existing.last_ok.is_some_and(|t| now - t < fresh_secs)
            {
                return AnnounceAdmission::AlreadyFresh;
            }
            is_refresh = true;
        }
        if g.in_flight_probes.contains_key(&key)
            || g.pending_probes
                .iter()
                .any(|p| canonical_peer_key(&p.scheme, &p.host, p.port) == key)
        {
            return AnnounceAdmission::AlreadyFresh;
        }

        // Capacity checks before consuming rate-limit tokens or cooldown slots.
        if g.pending_probes.len() >= PROBE_QUEUE_MAX {
            return AnnounceAdmission::Busy;
        }
        if g.strict {
            let pending_same_cd = g
                .pending_probes
                .iter()
                .chain(g.in_flight_probes.values())
                .filter(|p| announce_cooldown_key(p.caller_ip) == cd_key)
                .count();
            if pending_same_cd >= 1 {
                return AnnounceAdmission::Busy;
            }
            let pending_same_pfx = g
                .pending_probes
                .iter()
                .chain(g.in_flight_probes.values())
                .filter(|p| announce_prefix_key(p.caller_ip) == pfx_key)
                .count();
            if pending_same_pfx >= announce_prefix_window_cap(caller_ip) {
                return AnnounceAdmission::Busy;
            }
            if !is_refresh {
                let known_pfx = g
                    .known
                    .values()
                    .filter(|q| q.source.as_deref() == Some(pfx_src.as_str()))
                    .count();
                if known_pfx >= announce_prefix_known_cap(caller_ip) {
                    return AnnounceAdmission::Busy;
                }
                if port != self.default_port {
                    let caller_str = caller_ip.to_string();
                    let host_canon = canonical_host(&host);
                    let known_ports = g
                        .known
                        .values()
                        .filter(|q| !q.named && q.port != self.default_port)
                        .filter(|q| {
                            canonical_host(&q.host) == host_canon
                                || q.ip.as_deref() == Some(caller_str.as_str())
                        })
                        .count();
                    let pending_ports = g
                        .pending_probes
                        .iter()
                        .chain(g.in_flight_probes.values())
                        .filter(|p| p.port != self.default_port)
                        .filter(|p| canonical_host(&p.host) == host_canon || p.caller_ip == caller_ip)
                        .count();
                    if known_ports + pending_ports >= self.lim.ports_per_host {
                        return AnnounceAdmission::Busy;
                    }
                }
            }
        }
        if !is_refresh {
            let announced_cap = (self.lim.peers_known / 2).max(1);
            let announced_now = g
                .known
                .values()
                .filter(|q| q.source.as_deref().is_some_and(|s| s.starts_with("announce:")))
                .count();
            if announced_now >= announced_cap {
                let has_stale_announced = g.known.values().any(|q| {
                    !q.named
                        && !g.active.contains(&q.url)
                        && q.source.as_deref().is_some_and(|s| s.starts_with("announce:"))
                        && q.last_ok.is_none_or(|t| now - t > DAY)
                });
                if !has_stale_announced {
                    return AnnounceAdmission::Busy;
                }
            }
        }

        // Global admission token bucket (independent of caller IP).
        let dt = (now - g.announce_refill_at).max(0.0);
        g.announce_tokens = (g.announce_tokens + dt * ANNOUNCE_GLOBAL_RATE).min(ANNOUNCE_GLOBAL_BURST);
        g.announce_refill_at = now;
        if g.announce_tokens < 1.0 {
            return AnnounceAdmission::RateLimited;
        }

        // Per-caller cooldown (IPv4 /32 or IPv6 /64). Fail closed if map is full of unexpired entries.
        if g.announce_cooldown.get(&cd_key).is_some_and(|until| now < *until) {
            return AnnounceAdmission::RateLimited;
        }
        if !g.announce_cooldown.contains_key(&cd_key) && g.announce_cooldown.len() >= ANNOUNCE_COOLDOWN_MAX {
            g.announce_cooldown.retain(|_, until| now < *until);
            if g.announce_cooldown.len() >= ANNOUNCE_COOLDOWN_MAX {
                return AnnounceAdmission::RateLimited;
            }
        }

        // Per-IPv4-/24 sliding window cap in strict mode (fail closed if full of unexpired entries).
        if g.strict && matches!(caller_ip, IpAddr::V4(_)) {
            if let Some(win) = g.announce_prefix_window.get_mut(&pfx_key) {
                while win.front().is_some_and(|until| now >= *until) {
                    win.pop_front();
                }
                if win.len() >= announce_prefix_window_cap(caller_ip) {
                    return AnnounceAdmission::RateLimited;
                }
            } else if g.announce_prefix_window.len() >= ANNOUNCE_COOLDOWN_MAX {
                g.announce_prefix_window.retain(|_, win| {
                    while win.front().is_some_and(|until| now >= *until) {
                        win.pop_front();
                    }
                    !win.is_empty()
                });
                if g.announce_prefix_window.len() >= ANNOUNCE_COOLDOWN_MAX {
                    return AnnounceAdmission::RateLimited;
                }
            }
        }

        // Commit admission.
        g.announce_tokens -= 1.0;
        g.announce_cooldown.insert(cd_key, now + cooldown);
        if g.strict && matches!(caller_ip, IpAddr::V4(_)) {
            g.announce_prefix_window
                .entry(pfx_key)
                .or_default()
                .push_back(now + cooldown);
        }
        g.pending_probes.push_back(PendingProbe {
            url: url.to_string(),
            scheme,
            host,
            port,
            caller_ip,
            public_only: !self.allow_private,
        });
        AnnounceAdmission::Queued
    }

    /// Take the next pending announced candidate for a dedicated probe worker.
    pub fn take_probe(&self) -> Option<PendingProbe> {
        let mut g = self.g.lock().unwrap();
        while let Some(probe) = g.pending_probes.pop_front() {
            if g.is_self(&probe.scheme, &probe.host, probe.port) {
                continue;
            }
            let key = canonical_peer_key(&probe.scheme, &probe.host, probe.port);
            if g.in_flight_probes.contains_key(&key) {
                continue;
            }
            g.in_flight_probes.insert(key, probe.clone());
            return Some(probe);
        }
        None
    }

    /// Release an in-flight probe slot on shutdown or panic without mutating `known`.
    pub fn cancel_probe(&self, probe: &PendingProbe) {
        let key = canonical_peer_key(&probe.scheme, &probe.host, probe.port);
        self.g.lock().unwrap().in_flight_probes.shift_remove(&key);
    }

    /// Number of currently queued + in-flight announcement probes (for tests).
    pub fn pending_probe_count(&self) -> usize {
        let g = self.g.lock().unwrap();
        g.pending_probes.len() + g.in_flight_probes.len()
    }

    /// Complete an async DNS + pinned `/p2p/info` reachability probe. Only verified candidates
    /// enter `known` or trigger eviction (preferring unproven / stale announced peers over organic peers).
    pub fn finish_probe(
        &self,
        probe: &PendingProbe,
        verified_ip: Option<IpAddr>,
        ok: bool,
        other_chain: bool,
    ) -> bool {
        let key = canonical_peer_key(&probe.scheme, &probe.host, probe.port);
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        g.in_flight_probes.shift_remove(&key);

        if !ok {
            let has_proven = g.known.values().any(|q| {
                canonical_peer_key(&q.scheme, &q.host, q.port) == key
                    && (q.named || g.active.contains(&q.url) || q.last_ok.is_some())
            });
            if !has_proven {
                let wait = if other_chain {
                    self.lim.peer_other_chain_seconds
                } else {
                    self.lim.peer_retry_seconds
                };
                g.removed.insert(probe.url.clone(), now + wait);
                while g.removed.len() > 1024 {
                    g.removed.shift_remove_index(0);
                }
            }
            return false;
        }
        let Some(raw_ip) = verified_ip else { return false };
        let ip = canonical_ip(raw_ip);
        if g.is_self(&probe.scheme, &probe.host, probe.port) {
            return false;
        }
        let ip_str = ip.to_string();

        // Refresh an already-known canonical peer without displacing anything.
        if let Some(existing_url) = g
            .known
            .values()
            .find(|q| canonical_peer_key(&q.scheme, &q.host, q.port) == key)
            .map(|q| q.url.clone())
        {
            if let Some(p) = g.known.get_mut(&existing_url) {
                if !p.other_chain {
                    p.fails = 0;
                    p.last_ok = Some(now);
                    p.ip = Some(ip_str);
                }
            }
            g.fill(self.lim.peers_out);
            return true;
        }

        let pfx_key = announce_prefix_key(ip);
        let source = format!("announce:{pfx_key}");
        if g.strict {
            let known_pfx = g
                .known
                .values()
                .filter(|q| q.source.as_deref() == Some(source.as_str()))
                .count();
            if known_pfx >= announce_prefix_known_cap(ip) {
                return false;
            }
            if probe.port != self.default_port {
                let host_canon = canonical_host(&probe.host);
                let ports = g
                    .known
                    .values()
                    .filter(|q| !q.named && q.port != self.default_port)
                    .filter(|q| {
                        canonical_host(&q.host) == host_canon
                            || q.ip.as_deref() == Some(ip_str.as_str())
                    })
                    .count();
                if ports >= self.lim.ports_per_host {
                    return false;
                }
            }
        }

        // Enforce dedicated cap on announced peers so named + organically learned peers keep reserved capacity.
        let announced_cap = (self.lim.peers_known / 2).max(1);
        let announced_now = g
            .known
            .values()
            .filter(|q| q.source.as_deref().is_some_and(|s| s.starts_with("announce:")))
            .count();
        if announced_now >= announced_cap {
            let stale_announced: Vec<String> = g
                .known
                .values()
                .filter(|q| {
                    !q.named
                        && !g.active.contains(&q.url)
                        && q.source.as_deref().is_some_and(|s| s.starts_with("announce:"))
                        && q.last_ok.is_none_or(|t| now - t > DAY)
                })
                .map(|q| q.url.clone())
                .collect();
            if stale_announced.is_empty() {
                return false;
            }
            let v = &stale_announced[rand_below(stale_announced.len())];
            g.known.shift_remove(v);
        }

        if g.known.len() >= self.lim.peers_known {
            // Tiered victim selection: unproven strangers -> stale announced -> stale organic.
            let unproven: Vec<String> = g
                .known
                .values()
                .filter(|q| !q.named && !g.active.contains(&q.url) && q.last_ok.is_none())
                .map(|q| q.url.clone())
                .collect();
            let stale_announced: Vec<String> = if unproven.is_empty() {
                g.known
                    .values()
                    .filter(|q| {
                        !q.named
                            && !g.active.contains(&q.url)
                            && q.source.as_deref().is_some_and(|s| s.starts_with("announce:"))
                            && q.last_ok.is_some_and(|t| now - t > DAY)
                    })
                    .map(|q| q.url.clone())
                    .collect()
            } else {
                Vec::new()
            };
            let stale_organic: Vec<String> = if unproven.is_empty() && stale_announced.is_empty() {
                g.known
                    .values()
                    .filter(|q| {
                        !q.named
                            && !g.active.contains(&q.url)
                            && q.last_ok.is_some_and(|t| now - t > DAY)
                    })
                    .map(|q| q.url.clone())
                    .collect()
            } else {
                Vec::new()
            };
            let victims = if !unproven.is_empty() {
                unproven
            } else if !stale_announced.is_empty() {
                stale_announced
            } else {
                stale_organic
            };
            if victims.is_empty() {
                return false;
            }
            let v = &victims[rand_below(victims.len())];
            g.known.shift_remove(v);
        }

        g.removed.retain(|u, _| {
            u != &probe.url
                && !wire::peer_address(u)
                    .is_some_and(|(s, h, p)| canonical_peer_key(&s, &h, p) == key)
        });
        let mut p = Peer::new(
            &probe.url,
            false,
            (probe.scheme.clone(), probe.host.clone(), probe.port),
            now,
        );
        p.source = Some(source);
        p.ip = Some(ip_str);
        p.last_ok = Some(now);
        g.known.insert(probe.url.clone(), p);
        g.fill(self.lim.peers_out);
        true
    }

    // ------------------------------------------------------------ reading
    /// Runs `f` on the peer with that URL, if it is still known.
    pub fn with<T>(&self, url: &str, f: impl FnOnce(&mut Peer) -> T) -> Option<T> {
        let mut g = self.g.lock().unwrap();
        g.known.get_mut(url).map(f)
    }

    pub fn target(&self, url: &str) -> Option<Target> {
        self.with(url, |p| Target {
            url: p.url.clone(),
            scheme: p.scheme.clone(),
            host: p.host.clone(),
            port: p.port,
            public_only: p.public_only(self.allow_private),
        })
    }

    pub fn active_urls(&self) -> Vec<String> {
        let g = self.g.lock().unwrap();
        g.active.iter().filter(|u| g.known.contains_key(*u)).cloned().collect()
    }

    /// Peers whose turn it is and that are not busy; they are marked busy.
    pub fn take_due(&self, mono: f64) -> Vec<String> {
        let mut g = self.g.lock().unwrap();
        // resting peers come back when their time is up
        g.fill(self.lim.peers_out);
        let urls: Vec<String> = g.active.clone();
        let mut out = Vec::new();
        for u in urls {
            if let Some(p) = g.known.get_mut(&u) {
                if !p.busy && p.next_poll <= mono {
                    p.busy = true;
                    out.push(u);
                }
            }
        }
        out
    }

    /// Peers with news, connected and not busy; they are marked busy.
    pub fn take_pushable(&self) -> Vec<String> {
        let mut g = self.g.lock().unwrap();
        let urls: Vec<String> = g.active.clone();
        let mut out = Vec::new();
        for u in urls {
            if let Some(p) = g.known.get_mut(&u) {
                if !p.news.is_empty() && !p.busy && p.connected {
                    p.busy = true;
                    out.push(u);
                }
            }
        }
        out
    }

    /// Peers that left the asked set to make room for a returning one: the sync lets the core know.
    pub fn take_evicted(&self) -> Vec<String> {
        std::mem::take(&mut self.g.lock().unwrap().evicted)
    }

    /// Is the peer in the asked set now?
    pub fn asked(&self, url: &str) -> bool {
        self.g.lock().unwrap().active.iter().any(|u| u == url)
    }

    /// Every address that may be tried, asked or not.
    pub fn known_urls(&self) -> Vec<String> {
        self.g.lock().unwrap().known.keys().cloned().collect()
    }

    /// Addresses that answered at least once, the most recent first, at most `max`: what a wallet
    /// keeps between runs. Named (given) addresses are left out, the person gave those.
    pub fn answered_urls(&self, max: usize) -> Vec<String> {
        let g = self.g.lock().unwrap();
        let mut v: Vec<(&String, f64)> =
            g.known.iter().filter(|(_, p)| !p.named).filter_map(|(u, p)| p.last_ok.map(|t| (u, t))).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.into_iter().take(max).map(|(u, _)| u.clone()).collect()
    }

    pub fn count(&self) -> usize {
        let g = self.g.lock().unwrap();
        g.active.len()
    }

    /// The most work any asked peer stated lately, with its height: only from peers that answered within
    /// `fresh` seconds, were not told gone since, and are not resting on an unbacked claim (one that stated more work
    /// and gave no headers for it, or refused them `claim_tries` times, must not hold the node back). None when
    /// no peer qualifies.
    pub fn best_claim(&self, fresh: f64) -> Option<(u64, U512)> {
        let mono = self.mono();
        let g = self.g.lock().unwrap();
        g.active
            .iter()
            .filter_map(|u| g.known.get(u))
            .filter(|p| !p.other_chain && p.empty == 0 && p.unbacked < self.lim.claim_tries)
            .filter(|p| p.last_ok.is_some_and(|t| mono - t <= fresh))
            .filter_map(|p| p.claim)
            .max_by(|a, b| a.1.cmp(&b.1))
    }

    pub fn snapshot_list(&self) -> Vec<Value> {
        let g = self.g.lock().unwrap();
        let mono = self.mono();
        let now = (self.now_fn)(self.offset);
        g.active
            .iter()
            .filter_map(|u| g.known.get(u))
            .map(|p| {
                json!({
                    "address": p.url,
                    "ok": p.fails == 0 && p.last_ok.is_some(),
                    "height": p.info.as_ref().map(|i| i.0.clone()),
                    "seen": p.last_ok.map(|t| now - (mono - t) as i64),
                })
            })
            .collect()
    }

    /// At most PEERS_ANSWER_MAX addresses of public nodes this node reached itself in the last day,
    /// shuffled so every verified peer in the table gets fair gossip coverage.
    pub fn addresses_for_answer(&self) -> Vec<String> {
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        let mut out = Vec::new();
        for p in g.known.values() {
            let Some(ok) = p.last_ok else { continue };
            if now - ok > DAY || p.other_chain {
                continue;
            }
            if g.is_self(&p.scheme, &p.host, p.port) {
                continue;
            }
            let Some(ip) = &p.ip else { continue };
            if !(self.allow_private || is_public_str(ip)) {
                continue;
            }
            out.push(p.url.clone());
        }
        // Fisher-Yates shuffle using the table's PRNG so callers don't pile onto the same first 4 peers.
        for i in (1..out.len()).rev() {
            let j = ((g.random() * (i + 1) as f64) as usize).min(i);
            out.swap(i, j);
        }
        out.truncate(self.lim.peers_answer_max);
        out
    }

    /// The URL of an asked peer at that address.
    pub fn by_ip(&self, ip: &str) -> Option<String> {
        let g = self.g.lock().unwrap();
        g.known
            .values()
            .find(|p| p.ip.as_deref() == Some(ip) && g.active.contains(&p.url))
            .map(|p| p.url.clone())
    }

    // ------------------------------------------------------------ outcomes
    /// The peer answered on our chain. Returns false if another asked peer is at the same address:
    /// this one is then taken out of the asked set (it stays known, and may be asked again later).
    pub fn ok(&self, url: &str, ip: Option<&str>) -> bool {
        let mono = self.mono();
        let mut g = self.g.lock().unwrap();
        let Some(p) = g.known.get_mut(url) else { return true };
        if let Some(ip) = ip {
            p.ip = Some(ip.to_string());
        }
        let (named, mine) = (p.named, p.ip.clone());
        if g.strict && !named && mine.is_some() && g.active.iter().any(|u| u == url) {
            let twin = g.active.iter().any(|u| u != url && g.known.get(u).is_some_and(|q| q.ip == mine));
            if twin {
                g.active.retain(|u| u != url);
                g.fill(self.lim.peers_out);
                return false;
            }
        }
        let p = g.known.get_mut(url).unwrap();
        p.fails = 0;
        p.last_ok = Some(mono);
        true
    }

    /// Returns true if the peer was replaced (dropped from the asked set).
    pub fn fail(&self, url: &str, points: u32) -> bool {
        let mut g = self.g.lock().unwrap();
        let Some(p) = g.known.get_mut(url) else { return false };
        p.fails += 1;
        p.points += points;
        g.maybe_drop(url, &self.lim)
    }

    /// The peer stated more work than ours, gave nothing new for it and a request failed, for whatever reason
    /// (`busy` too). A peer may be busy now and then, so this adds no points; after `peer_fails` such polls
    /// a learned peer rests like a peer that cannot be reached. A named peer (one set by hand, or a built-in
    /// seed) is never dropped for it: its word already stops counting after `claim_tries`, and a seed that is
    /// busy at launch must still be asked. Returns true if it left the asked set.
    pub fn unbacked(&self, url: &str) -> bool {
        let mut g = self.g.lock().unwrap();
        let Some(p) = g.known.get_mut(url) else { return false };
        p.unbacked = p.unbacked.saturating_add(1);
        if p.unbacked < self.lim.peer_fails || p.named {
            return false;
        }
        let fails = p.fails;
        p.fails = fails.max(self.lim.peer_fails);
        let left = g.maybe_drop(url, &self.lim);
        if !left {
            // the last named peer stays, and is asked as often as before
            if let Some(p) = g.known.get_mut(url) {
                p.fails = fails;
            }
        }
        left
    }

    pub fn penalise(&self, url: &str, points: u32) -> bool {
        let mut g = self.g.lock().unwrap();
        let Some(p) = g.known.get_mut(url) else { return false };
        p.points += points;
        g.maybe_drop(url, &self.lim)
    }

    pub fn mark_other_chain(&self, url: &str) {
        let mut g = self.g.lock().unwrap();
        if let Some(p) = g.known.get_mut(url) {
            p.other_chain = true;
            g.drop_peer(url, &self.lim);
        }
    }

    /// When to ask a failing peer again: SYNC_EVERY, doubled for every failure, at most 60 seconds.
    pub fn backoff(&self, url: &str) {
        let mono = self.mono();
        let every = self.lim.sync_every;
        self.with(url, |p| p.next_poll = mono + (every * 2f64.powi(p.fails.min(4) as i32)).min(60.0));
    }

    /// The next poll. A peer that claimed more work than ours and gave no headers for it (`empty`)
    /// is asked less often: the wait doubles each time, up to a minute (INTERFACE §2).
    pub fn schedule(&self, url: &str) {
        let mono = self.mono();
        let every = self.lim.sync_every;
        let mut g = self.g.lock().unwrap();
        let r = g.random();
        if let Some(p) = g.known.get_mut(url) {
            if p.empty > 0 {
                p.next_poll = mono + (every * 2f64.powi(p.empty.min(8) as i32)).min(60.0);
            } else {
                p.next_poll = mono + every * (0.8 + 0.4 * r);
            }
        }
    }

    // ------------------------------------------------------------ news
    /// Put news on the queue of every asked peer except the one it came from: `exclude`, the peer it
    /// was fetched from, or the peer at `exclude_ip` when the post came from outside. When the queue
    /// of a peer is full (by count or bytes) the oldest news goes: a slow peer learns by asking.
    pub fn post_news(&self, kind: &'static str, payload: &[u8], exclude_ip: Option<&str>, exclude: Option<&str>) -> usize {
        let mut g = self.g.lock().unwrap();
        let targets: Vec<String> = g
            .active
            .iter()
            .filter(|u| g.known.get(*u).is_some_and(|p| !p.other_chain))
            .cloned()
            .collect();
        // only for a public address that names one peer: behind one router or on one machine,
        // several nodes share an address and the sender cannot be told from the others
        let same: Vec<&String> = match exclude_ip {
            Some(ip) if is_public_str(ip) => {
                targets.iter().filter(|u| g.known[*u].ip.as_deref() == Some(ip)).collect()
            }
            _ => Vec::new(),
        };
        let skip = if same.len() == 1 { Some(same[0].clone()) } else { None };
        let mut n = 0;
        for u in &targets {
            if skip.as_deref() == Some(u.as_str()) || exclude == Some(u.as_str()) {
                continue;
            }
            let p = g.known.get_mut(u).unwrap();
            p.news.push_back(News { kind, payload: payload.to_vec() });
            p.news_bytes += payload.len();
            while p.news.len() > self.lim.peer_queue || p.news_bytes > 8 * 1024 * 1024 {
                let old = p.news.pop_front().unwrap();
                p.news_bytes -= old.payload.len();
            }
            n += 1;
        }
        n
    }

    pub fn take_news(&self, url: &str, limit: usize) -> Vec<News> {
        self.with(url, |p| {
            let mut out = Vec::new();
            while out.len() < limit {
                let Some(x) = p.news.pop_front() else { break };
                p.news_bytes -= x.payload.len();
                out.push(x);
            }
            out
        })
        .unwrap_or_default()
    }
}
