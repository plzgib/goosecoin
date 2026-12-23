//! Connection slots and penalty points under a crowd of idle or misbehaving clients: idle kept
//! connections never lock a new visitor out, a named proxy's visitors are counted one by one, points
//! fade with time, and a proxy on the same machine is pointed out in the log.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::guard::{log, Guard};
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::net::server::ProxyNet;
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::params::Params;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;

fn params() -> Arc<Params> {
    let tp = vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

/// A small table, so that a crowd of connections needs few descriptors: 32 slots, 4 for each address.
fn small() -> NetLimits {
    NetLimits {
        conn_max: 32,
        conn_per_addr: 4,
        ..NetLimits::default()
    }
}

/// A node on all of this machine's IPv4 addresses (so 127.x.y.z reach it).
fn node(name: &str, host: &str, proxies: Vec<ProxyNet>, lim: NetLimits) -> (Arc<Node>, PathBuf) {
    let dir = std::env::temp_dir().join(format!("goose-hostile-slots-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::open(params(), &dir, None, &[], U512::ZERO, Limits::default()).unwrap();
    let opts = Options {
        host: host.into(),
        port: 0,
        public: false,
        peers: vec![],
        proxies,
        allow_private: true,
        origins: vec![],
        alone: true,
        discovery: false,
        start_sync: false,
        clock_offset: 0,
    };
    let n = Node::new(core, lim, opts, Some(&dir)).unwrap();
    n.start();
    (n, dir)
}

/// One GET on a kept connection; the status, or None when the connection was closed.
fn get(s: &mut TcpStream, path: &str, xff: Option<&str>) -> Option<u16> {
    let extra = xff.map(|a| format!("X-Forwarded-For: {a}\r\n")).unwrap_or_default();
    // a node that is not public answers /api/ only for a Host naming this PC and its port
    let port = s.peer_addr().ok()?.port();
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}\r\n").as_bytes())
        .ok()?;
    answer(s)
}

/// The status of the next answer on the connection, or None when it was closed.
fn answer(s: &mut TcpStream) -> Option<u16> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
            let len: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .map(|v| v.trim().parse().unwrap())
                .unwrap_or(0);
            while buf.len() < end + 4 + len {
                let n = s.read(&mut chunk).ok()?;
                if n == 0 {
                    return None;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            return head.split(' ').nth(1)?.parse().ok();
        }
        let n = s.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

fn conn(port: u16) -> TcpStream {
    let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s
}

/// True when the server closes `s` within `within`.
fn closed_within(s: &mut TcpStream, within: Duration) -> bool {
    s.set_read_timeout(Some(within)).unwrap();
    let mut b = [0u8; 64];
    matches!(s.read(&mut b), Ok(0))
        || matches!(s.read(&mut b), Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset)
}

#[test]
fn idle_kept_connections_behind_a_named_proxy_never_lock_out_a_new_visitor() {
    let (n, dir) = node(
        "proxy",
        "127.0.0.1",
        vec![ProxyNet::parse("127.0.0.1").unwrap()],
        small(),
    );
    let port = n.port();
    // eight visitors of the proxy hold every slot of the node with idle kept connections
    let mut held = Vec::new();
    for a in 0..8 {
        for _ in 0..4 {
            let mut s = conn(port);
            assert_eq!(
                get(&mut s, "/api/status", Some(&format!("198.51.100.{}", a + 1))),
                Some(200)
            );
            held.push(s);
        }
    }
    // a new visitor through the same proxy is still answered
    let mut v = conn(port);
    assert_eq!(get(&mut v, "/api/status", Some("203.0.113.200")), Some(200));
    // and with the table full the idle ones are not kept for the usual half minute
    let t = Instant::now();
    assert!(closed_within(&mut held[5], Duration::from_secs(10)));
    assert!(t.elapsed() < Duration::from_secs(10));
    drop(held);
    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn one_visitor_of_a_named_proxy_cannot_take_the_share_of_the_others() {
    let (n, dir) = node(
        "share",
        "127.0.0.1",
        vec![ProxyNet::parse("127.0.0.1").unwrap()],
        small(),
    );
    let port = n.port();
    let mut held = Vec::new();
    for _ in 0..4 {
        let mut s = conn(port);
        assert_eq!(get(&mut s, "/api/status", Some("198.51.100.7")), Some(200));
        held.push(s);
    }
    // the same proxy, other visitors: each is counted as itself, not as the proxy
    for a in 0..8 {
        let mut s = conn(port);
        assert_eq!(
            get(&mut s, "/api/status", Some(&format!("203.0.113.{}", a + 1))),
            Some(200)
        );
        held.push(s);
    }
    assert_eq!(get(&mut held[0], "/api/status", Some("198.51.100.7")), Some(200));
    drop(held);
    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_named_proxy_that_writes_ipv4_as_mapped_ipv6_names_the_same_visitors() {
    let (n, dir) = node(
        "mapped",
        "127.0.0.1",
        vec![ProxyNet::parse("127.0.0.1").unwrap()],
        small(),
    );
    let ask = |a: &str| get(&mut conn(n.port()), "/api/status", Some(a));
    assert!(n.guard.add_points("198.51.100.99", n.lim.ban_points));
    assert_eq!(ask("198.51.100.99"), Some(403));
    assert_eq!(ask("::ffff:198.51.100.99"), Some(403));
    assert_eq!(ask("198.51.100.100"), Some(200));
    // a ban earned in the mapped form is not a ban of every IPv4 visitor of that proxy
    assert!(n.guard.add_points("::ffff:203.0.113.7", n.lim.ban_points));
    assert_eq!(ask("::ffff:203.0.113.7"), Some(403));
    assert_eq!(ask("::ffff:203.0.113.8"), Some(200));
    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

/// A connection from a chosen source address of 127.0.0.0/8 (Linux answers on all of them).
#[cfg(target_os = "linux")]
fn conn_from(src: [u8; 4], port: u16) -> TcpStream {
    use std::os::fd::FromRawFd;
    #[repr(C)]
    struct SockaddrIn {
        family: u16,
        port: u16,
        addr: [u8; 4],
        zero: [u8; 8],
    }
    extern "C" {
        fn socket(domain: i32, ty: i32, proto: i32) -> i32;
        fn bind(fd: i32, a: *const SockaddrIn, len: u32) -> i32;
        fn connect(fd: i32, a: *const SockaddrIn, len: u32) -> i32;
    }
    let len = std::mem::size_of::<SockaddrIn>() as u32;
    let from = SockaddrIn {
        family: 2,
        port: 0,
        addr: src,
        zero: [0; 8],
    };
    let to = SockaddrIn {
        family: 2,
        port: port.to_be(),
        addr: [127, 0, 0, 1],
        zero: [0; 8],
    };
    // SAFETY: plain socket calls on structures of the size given; the descriptor is owned by the stream
    unsafe {
        let fd = socket(2, 1, 0);
        assert!(fd >= 0);
        let s = TcpStream::from_raw_fd(fd);
        assert_eq!(bind(fd, &from, len), 0);
        assert_eq!(connect(fd, &to, len), 0);
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sixteen_addresses_of_idle_kept_connections_never_lock_out_a_new_visitor() {
    let (n, dir) = node("direct", "0.0.0.0", vec![], small());
    let port = n.port();
    let mut held = Vec::new();
    for a in 0..8u8 {
        for _ in 0..4 {
            let mut s = conn_from([127, 0, 1, a + 1], port);
            assert_eq!(get(&mut s, "/api/status", None), Some(200));
            held.push(s);
        }
    }
    let mut v = conn_from([127, 0, 9, 9], port);
    assert_eq!(get(&mut v, "/api/status", None), Some(200));
    // an address that already holds its share still gets in, by an idle connection giving way
    let mut more = conn_from([127, 0, 1, 1], port);
    assert_eq!(get(&mut more, "/api/status", None), Some(200));
    drop(held);
    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

/// A slow trickle: the first bytes of a request, then nothing.
#[cfg(target_os = "linux")]
fn trickle(src: [u8; 4], port: u16, bytes: &[u8]) -> TcpStream {
    let mut s = conn_from(src, port);
    s.write_all(bytes).unwrap();
    s
}

#[cfg(target_os = "linux")]
#[test]
fn connections_with_a_request_still_arriving_never_lock_out_a_new_visitor() {
    let (n, dir) = node("trickle", "0.0.0.0", vec![], small());
    let port = n.port();
    // as many addresses as there are slots send one byte of a request and wait
    let mut held = Vec::new();
    for a in 0..32u8 {
        held.push(trickle([127, 0, 2, a + 1], port, b"G"));
    }
    // let the node read what was sent
    std::thread::sleep(Duration::from_millis(300));
    let mut v = conn_from([127, 0, 9, 9], port);
    assert_eq!(get(&mut v, "/api/status", None), Some(200));
    // and the same with the head of a post complete and its body not arriving
    drop(held);
    let mut held = Vec::new();
    for a in 0..32u8 {
        held.push(trickle(
            [127, 0, 3, a + 1],
            port,
            format!("POST /api/tx HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 100\r\n\r\nabc").as_bytes(),
        ));
    }
    std::thread::sleep(Duration::from_millis(300));
    let mut v = conn_from([127, 0, 9, 10], port);
    assert_eq!(get(&mut v, "/api/status", None), Some(200));
    drop(held);
    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_head_is_read_the_same_however_its_bytes_are_split() {
    let (n, dir) = node("split", "127.0.0.1", vec![], small());
    let port = n.port();
    let ask = format!("GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").into_bytes();
    let mut s = conn(port);
    let _ = s.set_nodelay(true);
    // every byte by itself
    for b in &ask {
        s.write_all(&[*b]).unwrap();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(answer(&mut s), Some(200));
    // on the same connection: a request with the start of the next one behind it, cut at each byte of the blank line
    for cut in ask.len() - 5..ask.len() {
        s.write_all(&[&ask[..], &ask[..cut]].concat()).unwrap();
        assert_eq!(answer(&mut s), Some(200), "cut at {cut}");
        std::thread::sleep(Duration::from_millis(20));
        s.write_all(&ask[cut..]).unwrap();
        assert_eq!(answer(&mut s), Some(200), "cut at {cut}");
    }
    // a bare line ending is still refused when it comes in two pieces
    s.write_all(b"GET /api/status HTTP/1.1\n").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    s.write_all(b"\n").unwrap();
    assert_eq!(answer(&mut s), Some(400));
    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(target_os = "linux")]
#[test]
fn a_head_or_body_that_runs_out_of_time_costs_points() {
    let lim = NetLimits {
        head_seconds: 1.0,
        body_seconds: 1.0,
        ..small()
    };
    let (n, dir) = node("late", "0.0.0.0", vec![], lim);
    let port = n.port();
    let mut a = trickle([127, 0, 5, 5], port, b"GET /api/sta");
    assert!(closed_within(&mut a, Duration::from_secs(5)));
    assert!(n.guard.points("127.0.5.5") > 0);
    let mut b = trickle(
        [127, 0, 5, 6],
        port,
        format!("POST /api/tx HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 100\r\n\r\nabc").as_bytes(),
    );
    assert!(closed_within(&mut b, Duration::from_secs(5)));
    assert!(n.guard.points("127.0.5.6") > 0);
    // a client that goes away on its own costs nothing
    let c = trickle([127, 0, 5, 7], port, b"GET /api/sta");
    drop(c);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(n.guard.points("127.0.5.7"), 0);
    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_proxy_on_the_same_machine_is_pointed_out_in_the_log() {
    let (n, dir) = node("hint", "127.0.0.1", vec![], small());
    let mut s = conn(n.port());
    assert_eq!(get(&mut s, "/api/status", Some("203.0.113.5")), Some(200));
    assert!(
        log::lines()
            .iter()
            .any(|l| l.contains("X-Forwarded-For") && l.contains("--proxy 127.0.0.1")),
        "{:?}",
        log::lines()
    );
    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn penalty_points_fade_with_time_and_a_steady_trickle_is_never_banned() {
    let g = Guard::new(NetLimits::default());
    let a = "203.0.113.9";
    g.add_points_at(a, 60, 0.0);
    assert_eq!(g.points_at(a, 0.0), 60);
    assert_eq!(g.points_at(a, 3600.0), 30);
    assert_eq!(g.points_at(a, 7200.0), 15);
    // a shared address that earns a few points every hour, for weeks, stays served
    for h in 1..24 * 30 {
        assert!(!g.add_points_at(a, 40, h as f64 * 3600.0), "banned at hour {h}");
    }
    assert!(!g.is_banned(a));
    // many points at once still ban, for the whole ban time
    let b = "203.0.113.10";
    assert!(g.add_points_at(b, 100, 0.0));
    assert!(g.is_banned(b));
}
