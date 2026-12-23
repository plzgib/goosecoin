//! Per-address tables: rate limits and penalty points (INTERFACE §6). Each table has
//! a bound and drops the oldest address when full. The lock guards the tables only. Points fade
//! (half of them every POINTS_HALF_LIFE seconds), so only a sender of many bad requests in a short
//! time is banned, not a shared address (an office, a carrier's NAT) that earns a few now and then.

use std::sync::Mutex;
use std::time::Instant;

use indexmap::IndexMap;

use super::limits::NetLimits;

/// Penalty points halve in this time; a ban, once given, still lasts its whole time.
pub const POINTS_HALF_LIFE: f64 = 3600.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Read,
    Post,
    Pool,
}

/// The key of every table: the address as text, an IPv6 /64 as one address (the same as the connection
/// slots in `server.rs`), so that a second address of the same /64 does not start from nothing. An IPv4
/// address written as IPv6 (`::ffff:a.b.c.d`) is that IPv4 address.
fn key(addr: &str) -> String {
    match addr.parse::<std::net::IpAddr>().map(|a| a.to_canonical()) {
        Ok(std::net::IpAddr::V6(a)) => {
            let mut o = a.octets();
            o[8..].fill(0);
            std::net::Ipv6Addr::from(o).to_string()
        }
        Ok(v4) => v4.to_string(),
        Err(_) => addr.to_string(),
    }
}

/// This PC talking to its own node: rate limits apply, penalty points and bans do not. A web page open
/// on the PC can make the node's own wallet look like a bad sender, and a stranger behind a proxy on
/// the same machine is told apart elsewhere.
fn is_loopback(addr: &str) -> bool {
    // the two addresses a program on this PC reaches a node on 127.0.0.1 / ::1 from; the rest of
    // 127.0.0.0/8 is only another address (the network tests use them as other peers)
    match addr.parse::<std::net::IpAddr>().map(|a| a.to_canonical()) {
        Ok(std::net::IpAddr::V4(a)) => a == std::net::Ipv4Addr::LOCALHOST,
        Ok(std::net::IpAddr::V6(a)) => a == std::net::Ipv6Addr::LOCALHOST,
        Err(_) => false,
    }
}

#[derive(Default)]
struct Tables {
    read: IndexMap<String, (f64, f64)>,
    post: IndexMap<String, (f64, f64)>,
    pool: IndexMap<String, (f64, f64)>,
    /// points and the guard's clock when they were last counted
    points: IndexMap<String, (f64, f64)>,
    banned: IndexMap<String, f64>,
}

pub struct Guard {
    lim: NetLimits,
    t0: Instant,
    t: Mutex<Tables>,
}

impl Guard {
    pub fn new(lim: NetLimits) -> Guard {
        Guard { lim, t0: Instant::now(), t: Mutex::new(Tables::default()) }
    }

    fn mono(&self) -> f64 {
        self.t0.elapsed().as_secs_f64()
    }

    /// True if a request of that kind from `addr` is within its rate (one token is taken).
    pub fn allow(&self, addr: &str, kind: Kind) -> bool {
        let addr = key(addr).as_str().to_owned();
        let addr = addr.as_str();
        let now = self.mono();
        let lim = &self.lim;
        let mut t = self.t.lock().unwrap();
        let (table, rate) = match kind {
            Kind::Pool => (&mut t.pool, lim.rate_pool),
            Kind::Post => (&mut t.post, lim.rate_post),
            Kind::Read => (&mut t.read, lim.rate_read),
        };
        let cap = rate * lim.burst_factor;
        let mut b = table.shift_remove(addr).unwrap_or((cap, now));
        b.0 = cap.min(b.0 + (now - b.1) * rate);
        b.1 = now;
        let ok = b.0 >= 1.0;
        if ok {
            b.0 -= 1.0;
        }
        table.insert(addr.to_string(), b);
        while table.len() > lim.table_addrs {
            table.shift_remove_index(0);
        }
        ok
    }

    /// Takes `tokens` more from the address's bucket of that kind: work that costs no points still
    /// makes its sender wait longer before the next request. The bucket refills at its usual rate.
    pub fn slow(&self, addr: &str, kind: Kind, tokens: f64) {
        let addr = key(addr);
        let now = self.mono();
        let lim = &self.lim;
        let mut t = self.t.lock().unwrap();
        let (table, rate) = match kind {
            Kind::Pool => (&mut t.pool, lim.rate_pool),
            Kind::Post => (&mut t.post, lim.rate_post),
            Kind::Read => (&mut t.read, lim.rate_read),
        };
        if let Some(b) = table.get_mut(&addr) {
            b.0 = (rate * lim.burst_factor).min(b.0 + (now - b.1) * rate) - tokens.max(0.0);
            b.1 = now;
        }
    }

    pub fn is_banned(&self, addr: &str) -> bool {
        if is_loopback(addr) {
            return false;
        }
        let addr = key(addr);
        let addr = addr.as_str();
        let now = self.mono();
        let mut t = self.t.lock().unwrap();
        match t.banned.get(addr) {
            None => false,
            Some(until) if now >= *until => {
                t.banned.shift_remove(addr);
                t.points.shift_remove(addr);
                false
            }
            Some(_) => true,
        }
    }

    /// Points from the core's `penalty`. True if this call banned the address.
    pub fn add_points(&self, addr: &str, points: u32) -> bool {
        self.add_points_at(addr, points, self.mono())
    }

    /// `add_points` at the guard's clock `now` (seconds since the guard was made).
    pub fn add_points_at(&self, addr: &str, points: u32, now: f64) -> bool {
        if points == 0 || is_loopback(addr) {
            return false;
        }
        let addr = key(addr);
        let addr = addr.as_str();
        let mut t = self.t.lock().unwrap();
        let p = t.points.shift_remove(addr).map(|x| faded(x, now)).unwrap_or(0.0) + points as f64;
        t.points.insert(addr.to_string(), (p, now));
        while t.points.len() > self.lim.table_addrs {
            t.points.shift_remove_index(0);
        }
        if p >= self.lim.ban_points as f64 && !t.banned.contains_key(addr) {
            t.banned.insert(addr.to_string(), now + self.lim.ban_seconds);
            while t.banned.len() > self.lim.table_addrs {
                t.banned.shift_remove_index(0);
            }
            log::warn(&format!("banned address {addr} for {} seconds", self.lim.ban_seconds));
            return true;
        }
        false
    }

    pub fn points(&self, addr: &str) -> u32 {
        self.points_at(addr, self.mono())
    }

    /// The whole points of `addr` at the guard's clock `now`.
    pub fn points_at(&self, addr: &str, now: f64) -> u32 {
        self.t.lock().unwrap().points.get(key(addr).as_str()).map(|x| faded(*x, now) as u32).unwrap_or(0)
    }
}

/// Points counted at `at`, as they are at `now`.
fn faded((p, at): (f64, f64), now: f64) -> f64 {
    p * 0.5f64.powf((now - at).max(0.0) / POINTS_HALF_LIFE)
}

pub mod log {
    //! The node's log: lines to standard error, the last ones kept for /local/status.
    use std::collections::VecDeque;
    use std::sync::Mutex;

    static RING: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

    /// Anything a peer sent, made safe for a log line: ASCII only, escapes, cut short.
    pub fn esc(text: &str, limit: usize) -> String {
        text.chars()
            .take(limit)
            .map(|c| if (' '..='~').contains(&c) { c.to_string() } else { format!("\\x{:02x}", c as u32 & 0xff) })
            .collect()
    }

    fn line(level: &str, text: &str) {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let l = format!("{t} {level} {text}");
        eprintln!("{l}");
        let mut r = RING.lock().unwrap();
        r.push_back(esc(&l, 300));
        while r.len() > 50 {
            r.pop_front();
        }
    }

    pub fn info(text: &str) {
        line("INFO", text);
    }

    pub fn warn(text: &str) {
        line("WARNING", text);
    }

    pub fn error(text: &str) {
        line("ERROR", text);
    }

    pub fn debug(text: &str) {
        if std::env::var("GOOSENODE_LOG").map(|v| v.eq_ignore_ascii_case("debug")).unwrap_or(false) {
            line("DEBUG", text);
        }
    }

    pub fn lines() -> Vec<String> {
        RING.lock().unwrap().iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard() -> Guard {
        Guard::new(NetLimits::default())
    }

    #[test]
    fn loopback_is_never_charged_or_banned() {
        let g = guard();
        for _ in 0..50 {
            assert!(!g.add_points("127.0.0.1", 20));
        }
        assert!(!g.is_banned("127.0.0.1"));
        assert_eq!(g.points("127.0.0.1"), 0);
        assert!(!g.is_banned("::1"));
        // another address of 127.0.0.0/8 is just another address
        for _ in 0..10 {
            g.add_points("127.0.0.9", 20);
        }
        assert!(g.is_banned("127.0.0.9"));
    }

    #[test]
    fn other_addresses_are_still_banned() {
        let g = guard();
        let mut banned = false;
        for _ in 0..10 {
            banned |= g.add_points("203.0.113.9", 20);
        }
        assert!(banned && g.is_banned("203.0.113.9"));
    }

    #[test]
    fn an_ipv6_64_is_one_address() {
        let g = guard();
        for _ in 0..10 {
            g.add_points("2001:db8:1:2::1", 20);
        }
        assert!(g.is_banned("2001:db8:1:2::2"));
        assert!(!g.is_banned("2001:db8:1:3::1"));
        let ok = (0..200).filter(|i| g.allow(&format!("2001:db8:9:9::{i:x}"), Kind::Post)).count();
        assert!(ok < 200);
    }

    #[test]
    fn ipv4_mapped_ipv6_matches_plain_ipv4() {
        let g = guard();
        assert!(g.add_points_at("203.0.113.7", 100, 0.0));
        assert!(g.is_banned("::ffff:203.0.113.7"));
        assert_eq!(g.points_at("::ffff:203.0.113.7", 0.0), 100);
        assert!(!g.is_banned("::ffff:203.0.113.8"));
        // the other way round: points given to the mapped form are that visitor's alone
        assert!(g.add_points_at("::ffff:198.51.100.7", 100, 0.0));
        assert!(g.is_banned("198.51.100.7"));
        assert!(!g.is_banned("::ffff:198.51.100.8") && !g.is_banned("198.51.100.8"));
        // one bucket for both forms, another one for the next visitor
        let g = Guard::new(NetLimits { rate_post: 0.001, burst_factor: 1000.0, ..NetLimits::default() });
        assert!(g.allow("192.0.2.7", Kind::Post));
        assert!(!g.allow("::ffff:192.0.2.7", Kind::Post));
        assert!(g.allow("::ffff:192.0.2.8", Kind::Post));
        // this PC is this PC in both forms
        assert!(!g.add_points("::ffff:127.0.0.1", 200) && !g.is_banned("::ffff:127.0.0.1"));
    }
}
