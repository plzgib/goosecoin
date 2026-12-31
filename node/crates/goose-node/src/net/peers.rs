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
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Mutex;
use std::time::Instant;

use indexmap::IndexMap;
use goose_rules::bigint::U512;
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};

use super::client::{is_public, is_public_str};
use super::limits::NetLimits;
use super::wire;

const DAY: f64 = 24.0 * 3600.0;
/// At most this many addresses of one network ([`Peer::net_key`]) in one `peers` answer, so that one
/// provider's block cannot fill the list a node hands out (06 §1 policy, not a chain rule).
const ANSWER_PER_NET: usize = 2;
/// Addresses found to be this node itself, kept so that they are never learned or dialed again.
const SELF_MAX: usize = 64;
/// At most this many addresses that asked to be listed ([`Peers::announce`]) are known at once, checked or
/// not, so that they never crowd out the peers a node found itself (issue 96; 06 §1 policy, not a chain rule).
pub const ANNOUNCED_MAX: usize = 16;
/// ... and of them at most this many in one network ([`net_of`]: an IPv4 /16, an IPv6 /32).
pub const ANNOUNCED_PER_NET: usize = 2;
/// One calling network has at most this many addresses listed, and one of them waiting for its check.
pub const ANNOUNCED_PER_CALLER: usize = 2;
/// At most this many asked peers came in by asking to be listed: the other slots stay for named and learned peers.
pub const ANNOUNCED_OUT: usize = 2;
/// A listed address is checked again after this long, so that one that went away leaves the answers.
pub const RECHECK_SECONDS: f64 = 1200.0;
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

/// Puts the list in a random order (Fisher-Yates, from the system's random source).
fn shuffle<T>(v: &mut [T]) {
    for i in (1..v.len()).rev() {
        v.swap(i, rand_below(i + 1));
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

/// One spelling for every way of writing the same peer address: `scheme://host:port` with the port written
/// out unless it is the scheme's own (443, 80), an IPv6 address in its short form and an IPv4 address written as IPv6 (`[::ffff:a.b.c.d]`)
/// as plain IPv4. Two URLs with the same key are the same peer.
pub fn peer_key(url: &str) -> Option<String> {
    let (scheme, host, port) = wire::peer_address(url)?;
    Some(key_of(&scheme, &host, port))
}

/// The address in its one spelling ([`peer_key`]), read back: what a learned or saved peer is kept,
/// dialed and passed on as, so that an odd spelling of an honest peer (an IPv4 address written as IPv6,
/// which some systems cannot dial) cannot stand in for it.
fn canonical(parsed: (String, String, u16)) -> Option<(String, (String, String, u16))> {
    let url = key_of(&parsed.0, &parsed.1, parsed.2);
    let p = wire::peer_address(&url)?;
    Some((url, p))
}

fn key_of(scheme: &str, host: &str, port: u16) -> String {
    // the scheme's own port is left out, as nodes have always written it (older nodes compare addresses
    // as text, so `https://x:443` next to `https://x` would be two peers to them)
    let port = if (scheme, port) == ("https", 443) || (scheme, port) == ("http", 80) { String::new() } else { format!(":{port}") };
    match host.parse::<Ipv6Addr>() {
        Ok(a) => match a.to_ipv4_mapped() {
            Some(v4) => format!("{scheme}://{v4}{port}"),
            None => format!("{scheme}://[{a}]{port}"),
        },
        Err(_) => format!("{scheme}://{host}{port}"),
    }
}

/// The network of an address ([`Peer::net_key`]): the /16 of an IPv4 address, the /32 of an IPv6 one, else
/// the text itself (a host name).
pub fn net_of(addr: &str) -> String {
    match addr.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => format!("{}.{}", a.octets()[0], a.octets()[1]),
        Ok(IpAddr::V6(a)) => match a.to_ipv4_mapped() {
            Some(v4) => format!("{}.{}", v4.octets()[0], v4.octets()[1]),
            None => a.segments()[..2].iter().map(|x| format!("{x:x}")).collect::<Vec<_>>().join(":"),
        },
        Err(_) => addr.to_string(),
    }
}

#[derive(Clone)]
pub struct News {
    pub kind: &'static str,
    pub payload: Vec<u8>,
}

pub struct Peer {
    pub url: String,
    /// [`peer_key`] of `url`
    key: String,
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
    /// it asked to be listed ([`Peers::announce`]), from this network ([`net_of`] of the caller)
    pub announced: Option<String>,
    /// an address that asked to be listed and passed this node's own check: only then is it asked or handed out
    pub vouched: bool,
    /// when it was last checked (an announced address), and how many checks in a row it failed since it passed
    pub checked_at: f64,
    pub check_fails: u32,
    /// checks in a row that could not be done (it, or this node's core, was busy)
    pub check_busy: u32,
}

impl Peer {
    fn new(url: &str, named: bool, parsed: (String, String, u16), now: f64) -> Peer {
        Peer {
            url: url.to_string(),
            key: key_of(&parsed.0, &parsed.1, parsed.2),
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
            announced: None,
            vouched: false,
            checked_at: 0.0,
            check_fails: 0,
            check_busy: 0,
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

    /// Its network: the /16 of an IPv4 address, the /32 of an IPv6 one (else the host name). A /32 is
    /// about what one provider holds, as a /16 is for IPv4 (Bitcoin Core groups the same way); with
    /// /64 or /48 groups one cheap block, or free tunnel-broker /48s, would count as thousands of networks.
    fn net_key(&self) -> String {
        net_of(self.ip_key())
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
    /// peers dropped, by [`peer_key`] (until when), so that they are not learned again at once
    removed: IndexMap<String, f64>,
    /// addresses that turned out to be this node itself, by [`peer_key`] (at most SELF_MAX)
    me: IndexMap<String, ()>,
    rng: u64,
    /// asked peers that a returning peer took the place of (the sync lets the core know)
    evicted: Vec<String>,
    t0: Instant,
    /// learned peers are held to one asked peer for each address (off when private addresses are allowed)
    strict: bool,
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
    /// random for each run and never sent: `/p2p/info` carries a fresh salt and a tag made with it
    /// ([`Peers::nonce`]), so only this node can tell its own answers, and two answers cannot be linked
    secret: hmac::Key,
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
    fn fill(&mut self, want: usize) {
        let known = &self.known;
        self.active.retain(|u| known.contains_key(u));
        let now = self.t0.elapsed().as_secs_f64();
        while self.active.len() < want {
            let asked: Vec<&Peer> = self.active.iter().filter_map(|u| self.known.get(u)).collect();
            // an address that asked to be listed is asked only once it passed the check, and only a few of them
            let listed_room = asked.iter().filter(|q| q.announced.is_some()).count() < ANNOUNCED_OUT;
            // best first: operator-named, then ones that answered, then those whose network holds the
            // fewest asked peers, then the fewest points and failures, then the oldest
            let best = self
                .known
                .values()
                .filter(|p| !self.active.contains(&p.url) && !p.other_chain && p.retry_at <= now)
                .filter(|p| p.named || !self.strict || !asked.iter().any(|q| q.ip_key() == p.ip_key()))
                .filter(|p| p.announced.is_none() || (p.vouched && listed_room))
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
            .filter(|p| !p.named && !p.other_chain && p.announced.is_none() && p.last_ok.is_some_and(|t| now - t <= DAY))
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

    /// Room for one more known peer: when the table is full, a victim goes (not named, not asked, and not one
    /// that answered lately). False if there is none.
    fn room(&mut self, now: f64, max: usize) -> bool {
        if self.known.len() < max {
            return true;
        }
        let victims: Vec<String> = self
            .known
            .values()
            .filter(|q| !q.named && !self.active.contains(&q.url) && q.last_ok.is_none_or(|t| now - t > DAY))
            .map(|q| q.url.clone())
            .collect();
        if victims.is_empty() {
            return false;
        }
        let v = &victims[rand_below(victims.len())];
        self.known.shift_remove(v);
        true
    }

    /// A failed check of an announced address: one never listed is forgotten, a listed one after a second
    /// failure in a row (and checked again in a minute meanwhile). Never a ban.
    fn strike(&mut self, url: &str, now: f64) {
        let Some(p) = self.known.get_mut(url) else { return };
        p.busy = false;
        p.check_busy = 0;
        p.check_fails += 1;
        if !p.vouched || p.check_fails >= 2 {
            self.forget(url);
        } else {
            p.checked_at = now - RECHECK_SECONDS + 60.0;
        }
    }

    /// Forgets a peer without a ban: it is not written to `removed`, so it may come back at once.
    fn forget(&mut self, url: &str) {
        self.known.shift_remove(url);
        if self.active.iter().any(|u| u == url) {
            self.active.retain(|u| u != url);
            self.evicted.push(url.to_string()); // the sync lets the core know
        }
    }

    fn last_named(&self, url: &str) -> bool {
        let p = &self.known[url];
        p.named && !self.known.values().any(|q| q.named && q.url != url && !q.other_chain)
    }

    fn drop_peer(&mut self, url: &str, lim: &NetLimits) {
        self.active.retain(|u| u != url);
        let (named, other, key) = match self.known.get(url) {
            Some(p) => (p.named, p.other_chain, p.key.clone()),
            None => return,
        };
        if !named || other {
            self.known.shift_remove(url);
        }
        if !named {
            let now = self.t0.elapsed().as_secs_f64();
            // a peer on another chain is not wanted back for a long time
            let wait = if other { lim.peer_other_chain_seconds } else { lim.peer_retry_seconds };
            self.removed.insert(key, now + wait);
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
        let mut secret = [0u8; 32];
        if SystemRandom::new().fill(&mut secret).is_err() {
            secret[..8].copy_from_slice(&seed.to_le_bytes()); // only to spot this node itself
        }
        Peers {
            lim,
            t0,
            allow_private,
            now_fn: unix_now,
            offset,
            default_port: TEST_PORT,
            secret: hmac::Key::new(hmac::HMAC_SHA256, &secret),
            g: Mutex::new(Inner {
                known: IndexMap::new(),
                active: Vec::new(),
                removed: IndexMap::new(),
                me: IndexMap::new(),
                rng: seed,
                evicted: Vec::new(),
                t0,
                strict: !allow_private,
            }),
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

    /// What this node sends as `nonce` in `/p2p/info`: 32 hex digits, a random salt and the first 8 bytes
    /// of HMAC-SHA256(secret of this run, salt). New for every answer, so it tells nobody else anything.
    /// None (no nonce sent) if the system's random source fails: a fixed salt would link the answers.
    pub fn nonce(&self) -> Option<String> {
        let mut salt = [0u8; 8];
        SystemRandom::new().fill(&mut salt).ok()?;
        let tag = hmac::sign(&self.secret, &salt);
        let mut b = salt.to_vec();
        b.extend_from_slice(&tag.as_ref()[..8]);
        Some(crate::hex(&b))
    }

    /// Was this `nonce` made by this node (in this run)? Then the peer that sent it is this node.
    pub fn own_nonce(&self, text: &str) -> bool {
        if text.len() != 32 {
            return false;
        }
        let Ok(b) = goose_rules::codec::from_hex(text) else { return false };
        if b.len() != 16 {
            return false;
        }
        hmac::sign(&self.secret, &b[..8]).as_ref()[..8] == b[8..]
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
        let key = key_of(&parsed.0, &parsed.1, parsed.2);
        let mut g = self.g.lock().unwrap();
        // the same peer learned under another spelling gives way to the operator's
        let twins: Vec<String> =
            g.known.values().filter(|q| !q.named && q.key == key && q.url != url).map(|q| q.url.clone()).collect();
        for t in twins {
            g.known.shift_remove(&t);
            if g.active.contains(&t) {
                g.active.retain(|u| *u != t);
                g.evicted.push(t); // the sync lets the core know
            }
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
        let Some((url, parsed)) = wire::peer_address(url).and_then(canonical) else { return false };
        let url = url.as_str();
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        if g.me.contains_key(url) || g.known.values().any(|q| q.key == url) || g.known.len() >= self.lim.peers_known {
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
    /// answered cannot push out one that did. A peer already known under another spelling of its
    /// address, and this node itself, are not learned.
    pub fn learn(&self, url: &str, source: &str) -> bool {
        let Some((key, parsed)) = wire::peer_address(url).and_then(canonical) else { return false };
        let url = key.as_str();
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        if g.me.contains_key(url) || g.known.values().any(|q| q.key == url) {
            return false;
        }
        if g.removed.get(url).is_some_and(|until| now < *until) {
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
        if !g.room(now, self.lim.peers_known) {
            return false;
        }
        g.removed.shift_remove(url);
        let mut p = Peer::new(url, false, parsed, now);
        p.source = Some(source.to_string());
        g.known.insert(url.to_string(), p);
        g.fill(self.lim.peers_out);
        true
    }

    /// A public node asks to be listed (`POST /p2p/peers`, issue 96; idea from SidGrip's PR 76). Nothing it
    /// says is trusted: the address waits, unproven, until this node checked it itself ([`Peers::take_check`]),
    /// and is neither asked nor handed out before. It need not be the caller's own address (a node behind a
    /// hosting proxy, NAT or on two IP versions calls from another). `caller` is the [`net_of`] of the caller:
    /// one network has one address waiting at a time and ANNOUNCED_PER_CALLER listed (nodes behind one provider's
    /// NAT or proxy share that). Listed addresses are not rotated: a newcomer could otherwise push honest ones
    /// out, so about 8 hosts in 8 networks, calling from 8 networks, can hold the list. `names_ok` is false when this node reaches peers through
    /// a proxy: a name would be looked up here, past the proxy, so only addresses (and onion names) are taken.
    /// Returns "accepted" (it waits for its check), "waiting" (asked before, the check is still to come),
    /// "listed" (known and handed out to others), "known" (known, not handed out now), "full" or "refused".
    pub fn announce(&self, url: &str, caller: &str, names_ok: bool) -> &'static str {
        let Some((key, parsed)) = wire::peer_address(url).and_then(canonical) else { return "refused" };
        match parsed.1.parse::<IpAddr>() {
            Ok(ip) if !(self.allow_private || is_public(&ip)) => return "refused",
            Err(_) if !names_ok && !parsed.1.ends_with(".onion") => return "refused",
            _ => {}
        }
        // the network's own port, or the web's: one host cannot stand in for many
        if !self.allow_private && ![self.default_port, 443, 80].contains(&parsed.2) {
            return "refused";
        }
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        if g.me.contains_key(&key) || g.removed.get(&key).is_some_and(|until| now < *until) {
            return "refused";
        }
        let mut upgrade = false;
        if let Some(q) = g.known.values().find(|q| q.key == key) {
            // what the asker may learn of its own address: whether the check is still to come, or whether it is
            // handed out now (issue 108); anyone can see the latter in the answers anyway
            if q.announced.is_some() && !q.vouched {
                return "waiting";
            }
            if self.handed_out(q, now) {
                return "listed";
            }
            // learned from gossip and not handed out: never reached, or not for over a day (a short outage), and
            // not asked now (the asked places are full). It would stay unchecked for good, so its own request puts
            // it in the queue, under the limits below. Its points do not count here: they never go down, and
            // one outage is already 50 (five timeouts). The check decides, as for a new address
            upgrade = q.announced.is_none()
                && !q.named
                && !q.busy
                && q.last_ok.is_none_or(|t| now - t > DAY)
                && !g.active.contains(&q.url);
            if !upgrade {
                return "known";
            }
        }
        let p = Peer::new(&key, false, parsed, now);
        let listed: Vec<&Peer> = g.known.values().filter(|q| q.announced.is_some()).collect();
        // names others listed for this very address do not count: the check puts the address in their place
        let lit = p.host.parse::<IpAddr>().ok();
        let alias = |q: &Peer| {
            q.host.parse::<IpAddr>().is_err() && lit.is_some() && q.ip.as_deref().and_then(|i| i.parse::<IpAddr>().ok()) == lit
        };
        if listed.len() >= ANNOUNCED_MAX
            || listed.iter().any(|q| !q.vouched && q.announced.as_deref() == Some(caller))
            || listed.iter().filter(|q| q.announced.as_deref() == Some(caller)).count() >= ANNOUNCED_PER_CALLER
            || listed.iter().filter(|q| q.net_key() == p.net_key() && !alias(q)).count() >= ANNOUNCED_PER_NET
        {
            return "full";
        }
        if upgrade {
            // a learned peer is kept under its canonical address, the key searched above
            let Some(q) = g.known.get_mut(&key) else { return "known" };
            q.source = Some("announce".to_string());
            q.announced = Some(caller.to_string());
            q.vouched = false;
            // a clean slate, like a new address
            q.points = 0;
            q.fails = 0;
            return "accepted";
        }
        if !g.room(now, self.lim.peers_known) {
            return "full";
        }
        let mut p = p;
        p.source = Some("announce".to_string());
        p.announced = Some(caller.to_string());
        g.known.insert(key, p);
        "accepted"
    }

    /// The next address that asked to be listed and is due for a check (listed ones whose check is
    /// RECHECK_SECONDS old first, then those never checked, oldest first). It is marked busy.
    pub fn take_check(&self) -> Option<String> {
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        let url = g
            .known
            .values()
            .filter(|p| p.announced.is_some() && !p.busy && (!p.vouched || now - p.checked_at >= RECHECK_SECONDS))
            // a due check again first: newcomers, however many, cannot keep the listed ones from being checked
            .min_by(|a, b| (!a.vouched, a.checked_at, a.first_seen).partial_cmp(&(!b.vouched, b.checked_at, b.first_seen)).unwrap_or(std::cmp::Ordering::Equal))
            .map(|p| p.url.clone())?;
        g.known.get_mut(&url).unwrap().busy = true;
        Some(url)
    }

    /// The address passed the check: it may now be asked and handed out, like a peer that answered. Not if
    /// ANNOUNCED_PER_NET listed ones are already in its network (a name may turn out to be anywhere), or another
    /// known peer is at its address: it is then forgotten. Returns true if it is listed.
    pub fn vouch(&self, url: &str) -> bool {
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        let Some(p) = g.known.get(url) else { return false };
        let (net, ip, literal) = (p.net_key(), p.ip.clone(), p.host.parse::<IpAddr>().is_ok());
        // another spelling of a machine already known (strict mode) would take a slot of its network from it. A
        // node's own address takes the place of a name someone else listed for it; otherwise the first stays.
        let (mut aliases, mut twin) = (Vec::new(), false);
        if g.strict && ip.is_some() {
            for q in g.known.values().filter(|q| q.url != url && q.ip == ip) {
                if literal && q.announced.is_some() && q.host.parse::<IpAddr>().is_err() {
                    aliases.push(q.url.clone());
                } else {
                    twin = true;
                }
            }
        }
        let crowd =
            g.known.values().filter(|q| q.url != url && q.vouched && q.net_key() == net && !aliases.contains(&q.url)).count();
        for a in &aliases {
            if !twin && crowd < ANNOUNCED_PER_NET {
                g.forget(a);
            }
        }
        if crowd >= ANNOUNCED_PER_NET || twin {
            g.forget(url);
            return false;
        }
        let p = g.known.get_mut(url).unwrap();
        p.busy = false;
        p.vouched = true;
        p.checked_at = now;
        p.check_fails = 0;
        p.check_busy = 0;
        p.last_ok = Some(now);
        g.fill(self.lim.peers_out);
        true
    }

    /// The address failed the check. One never listed is forgotten, a listed one after a second failure in a
    /// row (and checked again in a minute meanwhile). Never a ban: a stranger who names someone else's node,
    /// or a lot of dead ones, can neither keep that node out nor push real bans out of `removed`.
    pub fn check_failed(&self, url: &str) {
        let now = self.mono();
        self.g.lock().unwrap().strike(url, now);
    }

    /// The check could not be done (the address, or this node's core, was busy): it goes to the back of the
    /// queue (a listed one is tried again in a minute), so that one busy address cannot hold up the others.
    /// Three times in a row count as a failed check.
    pub fn check_later(&self, url: &str) {
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        let Some(p) = g.known.get_mut(url) else { return };
        p.busy = false;
        p.check_busy += 1;
        if p.check_busy >= 3 {
            g.strike(url, now);
        } else {
            p.checked_at = if p.vouched { now - RECHECK_SECONDS + 60.0 } else { now };
        }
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

    fn counts_locked(g: &Inner, now: f64) -> (usize, usize, usize) {
        let active = g.active.iter().filter(|u| g.known.contains_key(*u)).count();
        let known = g.known.len();
        let proven = g
            .known
            .values()
            .filter(|p| {
                !p.other_chain
                    && (p.announced.is_none() || p.vouched)
                    && p.last_ok.is_some_and(|ok| now - ok <= DAY)
            })
            .count();
        (active, known, proven)
    }

    /// Snapshot of asked peers and `(active, known, proven)` counts from one lock acquisition so
    /// `/local/status` never reports a `peers` list whose length disagrees with `net.peers_active`.
    pub fn snapshot_with_counts(&self) -> (Vec<Value>, (usize, usize, usize)) {
        let g = self.g.lock().unwrap();
        let mono = self.mono();
        let now = (self.now_fn)(self.offset);
        let list = g
            .active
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
            .collect();
        let counts = Self::counts_locked(&g, mono);
        (list, counts)
    }

    /// Does any asked peer state both more work than `work` and a height of at least `height`? Each peer's word is
    /// looked at by itself: the one that states the most work may state a low height. It counts only from peers that
    /// answered within `fresh` seconds, were not told gone since, and are not resting on an unbacked claim (one that
    /// stated more work and gave no headers for it, or refused them `claim_tries` times, must not hold the node back).
    pub fn any_claims(&self, fresh: f64, work: &U512, height: u64) -> bool {
        let mono = self.mono();
        let g = self.g.lock().unwrap();
        g.active
            .iter()
            .filter_map(|u| g.known.get(u))
            .filter(|p| !p.other_chain && p.empty == 0 && p.unbacked < self.lim.claim_tries)
            .filter(|p| p.last_ok.is_some_and(|t| mono - t <= fresh))
            .filter_map(|p| p.claim)
            .any(|(h, w)| w > *work && h >= height)
    }

    pub fn snapshot_list(&self) -> Vec<Value> {
        self.snapshot_with_counts().0
    }

    /// At most PEERS_ANSWER_MAX addresses of public nodes this node reached itself in the last day, in a
    /// new random order each time and at most ANSWER_PER_NET from one network: every such node gets its
    /// turn in the answers, not only the oldest ones, and one provider's block cannot fill them.
    pub fn addresses_for_answer(&self) -> Vec<String> {
        let now = self.mono();
        let g = self.g.lock().unwrap();
        let mut all: Vec<(&str, String)> = Vec::new();
        for p in g.known.values().filter(|p| self.handed_out(p, now)) {
            all.push((&p.url, p.net_key()));
        }
        shuffle(&mut all);
        let max = self.lim.peers_answer_max;
        let mut per_net: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        let mut out = Vec::new();
        let mut rest = Vec::new();
        for (url, net) in &all {
            let n = per_net.entry(net.as_str()).or_insert(0);
            if *n >= ANSWER_PER_NET {
                rest.push(*url);
                continue;
            }
            *n += 1;
            out.push(url.to_string());
            if out.len() >= max {
                return out;
            }
        }
        // room left (a young network on few providers): the others, so the answer does not shrink
        out.extend(rest.into_iter().take(max - out.len()).map(str::to_string));
        out
    }

    /// Whether a peer may be in the answers ([`Peers::addresses_for_answer`]): a node on this chain, reached in the
    /// last day at a public address, and, if it asked to be listed, one that passed its check.
    fn handed_out(&self, p: &Peer, now: f64) -> bool {
        let fresh = p.last_ok.is_some_and(|ok| now - ok <= DAY);
        let checked = p.announced.is_none() || p.vouched;
        let public = p.ip.as_deref().is_some_and(|ip| self.allow_private || is_public_str(ip));
        fresh && checked && public && !p.other_chain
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

    /// The peer answered with this node's own nonce: it is this node, under some address. A learned or
    /// saved address is dropped and never learned again. A named one rests instead, as long as a dropped
    /// peer waits: a seed name may stand for several nodes, this one among them.
    pub fn mark_self(&self, url: &str) {
        let now = self.mono();
        let mut g = self.g.lock().unwrap();
        g.active.retain(|u| u != url);
        let Some(p) = g.known.get_mut(url) else { return };
        if p.named {
            p.retry_at = now + self.lim.peer_retry_seconds;
            p.resting = false;
        } else {
            let key = p.key.clone();
            g.known.shift_remove(url);
            g.me.shift_remove(&key);
            g.me.insert(key, ());
            while g.me.len() > SELF_MAX {
                g.me.shift_remove_index(0);
            }
        }
        g.fill(self.lim.peers_out);
    }

    /// Is this address one that turned out to be this node itself?
    pub fn is_self(&self, url: &str) -> bool {
        peer_key(url).is_some_and(|k| self.g.lock().unwrap().me.contains_key(&k))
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
