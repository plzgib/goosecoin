//! Network and connection metrics on `GET /local/status`: live connection slots, bounded rolling
//! inbound client counts per surface (`/p2p/`, `/api/`, `/pool/`), outbound peer table summary, and
//! cumulative refusal counters. Counts only (never visitor addresses) and never exposed on `/api/status`.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::net::server::{ProxyNet, Request, INBOUND_WINDOW_SECS};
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

fn start_node(
    name: &str,
    host: &str,
    public: bool,
    proxies: Vec<ProxyNet>,
    peers: Vec<String>,
    lim: NetLimits,
    pool: bool,
) -> (Arc<Node>, PathBuf) {
    let dir = std::env::temp_dir().join(format!("goose-local-net-metrics-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::open(params(), &dir, None, &[], U512::ZERO, Limits::default()).unwrap();
    let opts = Options {
        host: host.into(),
        port: 0,
        public,
        peers,
        proxies,
        allow_private: true,
        origins: vec![],
        alone: true,
        discovery: false,
        start_sync: false,
        clock_offset: 0,
    };
    let n = Node::new(core, lim, opts, Some(&dir)).unwrap();
    if pool {
        n.serve_pool([7u8; 32], &dir, "metrics-test-pool").unwrap();
    }
    n.start();
    (n, dir)
}

fn conn(port: u16) -> TcpStream {
    let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s
}

/// Sends one HTTP/1.1 GET on a stream (kept alive unless `close`) and returns `(status, json)`.
fn get_json(s: &mut TcpStream, path: &str, headers: &[(&str, &str)], close: bool) -> (u16, Value) {
    let port = s.peer_addr().unwrap().port();
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if close {
        req.push_str("Connection: close\r\n");
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
            let status: u16 = head.split(' ').nth(1).unwrap().parse().unwrap();
            let len: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .map(|v| v.trim().parse().unwrap())
                .unwrap_or(0);
            while buf.len() < end + 4 + len {
                let n = s.read(&mut chunk).unwrap();
                assert!(n > 0, "unexpected EOF reading body");
                buf.extend_from_slice(&chunk[..n]);
            }
            let body: Value = serde_json::from_slice(&buf[end + 4..end + 4 + len]).unwrap();
            if close && (200..300).contains(&status) {
                // wait for the server's write-half shutdown (sent after post-write metrics update)
                loop {
                    match s.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => panic!("unexpected trailing bytes after close response: {n}"),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => panic!("expected EOF after close response: {e}"),
                    }
                }
            }
            return (status, body);
        }
        let n = s.read(&mut chunk).unwrap();
        assert!(n > 0, "unexpected EOF reading headers");
        buf.extend_from_slice(&chunk[..n]);
    }
}

fn local_status(n: &Node) -> Value {
    let mut s = conn(n.port());
    let (st, body) = get_json(&mut s, "/local/status", &[("X-Goose-Token", &n.local_token)], true);
    assert_eq!(st, 200, "local status failed: {body}");
    body
}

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
    let from = SockaddrIn { family: 2, port: 0, addr: src, zero: [0; 8] };
    let to = SockaddrIn { family: 2, port: port.to_be(), addr: [127, 0, 0, 1], zero: [0; 8] };
    // SAFETY: plain socket calls with exact sockaddr_in size; fd ownership transfers to TcpStream.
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

#[test]
fn local_status_exposes_net_metrics_and_api_status_does_not() {
    let lim = NetLimits {
        conn_max: 64,
        table_addrs: 12,
        ..NetLimits::default()
    };
    let (n, dir) = start_node("gate", "127.0.0.1", false, vec![], vec![], lim, false);

    // /local/status still requires the local token
    let mut s = conn(n.port());
    let (st, _) = get_json(&mut s, "/local/status", &[], true);
    assert_eq!(st, 403);

    // public /api/status must NOT expose the net metrics object
    let mut s = conn(n.port());
    let (st, api) = get_json(&mut s, "/api/status", &[], true);
    assert_eq!(st, 200);
    assert!(api.get("net").is_none(), "public /api/status must not expose net");

    // /p2p/ and /pool/ are closed on a non-public, non-pool node: rejected calls must not inflate inbound counts
    let mut s = conn(n.port());
    assert_eq!(get_json(&mut s, "/p2p/info", &[], true).0, 404);
    let mut s = conn(n.port());
    assert_eq!(get_json(&mut s, "/pool/info", &[], true).0, 404);

    // polling /local/status itself must not inflate inbound counts
    for _ in 0..3 {
        let body = local_status(&n);
        let net = body.get("net").expect("/local/status missing net object");
        assert_eq!(net["max_conns"], 64);
        assert_eq!(net["inbound_window_secs"], INBOUND_WINDOW_SECS);
        assert_eq!(net["inbound_max_addrs"], 12);
        assert!(net["open_conns"].as_u64().unwrap() >= 1);
        assert!(net["open_addrs"].as_u64().unwrap() >= 1);
        assert_eq!(net["inbound_p2p"], 0);
        assert_eq!(net["inbound_api"], 1, "only the one /api/status call should count");
        assert_eq!(net["inbound_pool"], 0);
        assert_eq!(net["peers_active"], 0);
        assert_eq!(net["peers_known"], 0);
        assert_eq!(net["peers_proven"], 0);
        assert_eq!(net["refused_too_many"], 0);
        assert_eq!(net["refused_busy"], 0);
        assert_eq!(net["refused_banned"], 0);
    }

    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn open_connections_and_inbound_surfaces_are_counted_without_leaking_addresses() {
    let lim = NetLimits {
        conn_max: 64,
        conn_per_addr: 8,
        idle_seconds: 120.0,
        ..NetLimits::default()
    };
    let (n, dir) = start_node(
        "surfaces",
        "127.0.0.1",
        true,
        vec![ProxyNet::parse("127.0.0.1").unwrap()],
        vec![],
        lim,
        true,
    );
    let port = n.port();

    let mut held = Vec::new();
    // two sockets from the same p2p visitor: 2 conns, 1 addr, 1 inbound_p2p
    for _ in 0..2 {
        let mut s = conn(port);
        assert_eq!(get_json(&mut s, "/p2p/info", &[("X-Forwarded-For", "198.51.100.10")], false).0, 200);
        held.push(s);
    }
    // second p2p visitor
    let mut s = conn(port);
    assert_eq!(get_json(&mut s, "/p2p/info", &[("X-Forwarded-For", "198.51.100.11")], false).0, 200);
    held.push(s);

    // two addresses in the same IPv6 /64 hitting /api/status: 2 conns, 1 addr, 1 inbound_api
    for v6 in ["2001:db8:42:1::1", "2001:db8:42:1::99"] {
        let mut s = conn(port);
        assert_eq!(get_json(&mut s, "/api/status", &[("X-Forwarded-For", v6)], false).0, 200);
        held.push(s);
    }
    // IPv4 and IPv4-mapped IPv6 for the same host hitting /api/status: 2 conns, 1 addr, +1 inbound_api
    for v4 in ["203.0.113.7", "::ffff:203.0.113.7"] {
        let mut s = conn(port);
        assert_eq!(get_json(&mut s, "/api/status", &[("X-Forwarded-For", v4)], false).0, 200);
        held.push(s);
    }
    // one pool visitor hitting /pool/info
    let mut s = conn(port);
    assert_eq!(get_json(&mut s, "/pool/info", &[("X-Forwarded-For", "198.51.100.55")], false).0, 200);
    held.push(s);

    // a bad /api/ request (400) holds an open slot while kept alive, but must not count in inbound_api
    let mut s = conn(port);
    assert_eq!(get_json(&mut s, "/api/block?id=not-hex", &[("X-Forwarded-For", "198.51.100.77")], false).0, 400);
    held.push(s);

    // keep-alive responses finish writing before the serving thread calls record_inbound(); poll
    // on one persistent status socket until all post-write updates settle while sockets stay open
    let mut status_sock = conn(port);
    let settle_open = Instant::now() + Duration::from_secs(5);
    let body = loop {
        let (st, b) = get_json(&mut status_sock, "/local/status", &[("X-Goose-Token", &n.local_token)], false);
        assert_eq!(st, 200);
        if b["net"]["inbound_p2p"] == 2 && b["net"]["inbound_api"] == 2 && b["net"]["inbound_pool"] == 1 {
            break b;
        }
        assert!(Instant::now() < settle_open, "inbound metrics did not settle: {}", b["net"]);
        std::thread::sleep(Duration::from_millis(40));
    };
    let net = &body["net"];
    let net_obj = net.as_object().expect("net must be a JSON object");
    assert_eq!(net_obj.len(), 14);
    for (k, v) in net_obj {
        assert!(v.is_u64(), "net.{k} must be an integer count, got {v}");
    }
    let net_raw = net.to_string();
    for needle in ["198.51.100.", "203.0.113.", "2001:db8:"] {
        assert!(!net_raw.contains(needle), "/local/status net leaked visitor IP prefix {needle}: {net_raw}");
    }
    // 9 held connections + 1 persistent connection reading /local/status
    assert_eq!(net["open_conns"], 10);
    // distinct owners: 198.51.100.10, .11, 2001:db8:42:1::, 203.0.113.7, 198.51.100.55, 198.51.100.77, 127.0.0.1
    assert_eq!(net["open_addrs"], 7);
    assert_eq!(net["inbound_p2p"], 2);
    assert_eq!(net["inbound_api"], 2);
    assert_eq!(net["inbound_pool"], 1);
    assert_eq!(net["inbound_max_addrs"], 16_384);

    // closing the held sockets lowers live counts while preserving the 5-minute rolling inbound counts
    drop(held);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut settled = false;
    while Instant::now() < deadline {
        let (st, body) = get_json(&mut status_sock, "/local/status", &[("X-Goose-Token", &n.local_token)], false);
        assert_eq!(st, 200);
        if body["net"]["open_conns"] == 1 {
            assert_eq!(body["net"]["open_addrs"], 1);
            assert_eq!(body["net"]["inbound_p2p"], 2);
            assert_eq!(body["net"]["inbound_api"], 2);
            assert_eq!(body["net"]["inbound_pool"], 1);
            settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    drop(status_sock);
    assert!(settled, "open_conns did not drop back to 1 after closing client sockets");

    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn untrusted_forwarded_header_cannot_inflate_inbound_counts() {
    let (n, dir) = start_node("untrusted-xff", "127.0.0.1", true, vec![], vec![], NetLimits::default(), false);
    for fake in ["198.51.100.1", "198.51.100.2", "198.51.100.3"] {
        let mut s = conn(n.port());
        assert_eq!(get_json(&mut s, "/p2p/info", &[("X-Forwarded-For", fake)], true).0, 200);
    }
    let body = local_status(&n);
    assert_eq!(body["net"]["inbound_p2p"], 1);
    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn peers_counts_reflect_active_known_and_proven_peers() {
    let lim = NetLimits {
        peers_out: 2,
        ..NetLimits::default()
    };
    let peers = vec![
        "http://198.51.100.1:8470".to_string(),
        "http://198.51.100.2:8470".to_string(),
    ];
    let (n, dir) = start_node("peers", "127.0.0.1", false, vec![], peers, lim, false);
    assert!(n.peers.learn("http://198.51.100.3:8470", "http://198.51.100.1:8470"));

    let net = local_status(&n)["net"].clone();
    assert_eq!(net["peers_active"], 2);
    assert_eq!(net["peers_known"], 3);
    assert_eq!(net["peers_proven"], 0);

    assert!(n.peers.ok("http://198.51.100.1:8470", Some("198.51.100.1")));
    assert!(n.peers.ok("http://198.51.100.2:8470", Some("198.51.100.2")));
    let net = local_status(&n)["net"].clone();
    assert_eq!(net["peers_active"], 2);
    assert_eq!(net["peers_known"], 3);
    assert_eq!(net["peers_proven"], 2);

    // marking a peer on another chain removes it from proven and replaces it in active
    n.peers.mark_other_chain("http://198.51.100.2:8470");
    let body = local_status(&n);
    assert_eq!(body["net"]["peers_active"], body["peers"].as_array().unwrap().len());
    assert_eq!(body["net"]["peers_active"], 2);
    assert_eq!(body["net"]["peers_proven"], 1);

    // an announced peer is not counted in peers_proven until it passes vouch(), even if last_ok is set
    assert_eq!(n.peers.announce("http://203.0.113.4:8470", "198.51", true), "accepted");
    assert!(n.peers.ok("http://203.0.113.4:8470", Some("203.0.113.4")));
    let net = local_status(&n)["net"].clone();
    assert_eq!(net["peers_proven"], 1);
    assert!(n.peers.vouch("http://203.0.113.4:8470"));
    let net = local_status(&n)["net"].clone();
    assert_eq!(net["peers_proven"], 2);

    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn refusal_counters_track_rate_limits_bans_and_busy_answers() {
    let lim = NetLimits {
        // 1-token burst (rate * burst = 1.0) with a 20-second refill so CI jitter cannot refill mid-test
        rate_read: 0.05,
        burst_factor: 20.0,
        answer_per_addr: 65_536,
        ..NetLimits::default()
    };
    let (n, dir) = start_node(
        "refusals",
        "127.0.0.1",
        true,
        vec![ProxyNet::parse("127.0.0.1").unwrap()],
        vec![],
        lim,
        false,
    );
    let port = n.port();

    // 429 too_many: first read consumes the 1-token burst, immediate second read is refused with 429
    let mut s = conn(port);
    assert_eq!(get_json(&mut s, "/api/status", &[("X-Forwarded-For", "198.51.100.42")], false).0, 200);
    let (st, body) = get_json(&mut s, "/api/status", &[("X-Forwarded-For", "198.51.100.42")], true);
    assert_eq!(st, 429);
    assert_eq!(body["error"], "too_many");

    // 403 banned via proxied admit path: banning plain IPv4 also rejects IPv4-mapped IPv6,
    // while leaving an unrelated IPv4 unaffected
    assert!(n.guard.add_points("198.51.100.99", n.lim.ban_points));
    let mut s = conn(port);
    let (st, body) = get_json(&mut s, "/api/status", &[("X-Forwarded-For", "198.51.100.99")], true);
    assert_eq!(st, 403);
    assert_eq!(body["error"], "not_allowed");
    let mut s = conn(port);
    let (st, body) = get_json(&mut s, "/api/status", &[("X-Forwarded-For", "::ffff:198.51.100.99")], true);
    assert_eq!(st, 403);
    assert_eq!(body["error"], "not_allowed");
    let mut s = conn(port);
    assert_eq!(get_json(&mut s, "/api/status", &[("X-Forwarded-For", "198.51.100.100")], true).0, 200);

    // 503 busy: /p2p/blocks reserves 2 * bytes + 4096 (104_096 > answer_per_addr 65_536)
    let mut s = conn(port);
    let (st, body) = get_json(
        &mut s,
        "/p2p/blocks?from=0&bytes=50000",
        &[("X-Forwarded-For", "198.51.100.88")],
        true,
    );
    assert_eq!(st, 503);
    assert_eq!(body["error"], "busy");

    // exhaust the entire per-address answer budget for distinct visitors (.89 and .90, each with
    // a fresh 1-token read bucket): a handler 503 busy whose error response also fails answers.take()
    // must increment refused_busy once (never twice), and a 200 handler downgraded to 503 busy
    // increments refused_busy once without counting inbound_api
    for addr in ["198.51.100.89", "198.51.100.90"] {
        let dummy_req = Request {
            method: "GET".into(),
            path: "/api/status".into(),
            query: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
            addr: addr.into(),
            sock_addr: "127.0.0.1".into(),
            port,
            held: std::cell::Cell::new(0),
        };
        assert!(n.server.answers.reserve(&dummy_req, 65_536));
    }
    let mut s = conn(port);
    let (st, body) = get_json(
        &mut s,
        "/p2p/blocks?from=0&bytes=50000",
        &[("X-Forwarded-For", "198.51.100.89")],
        true,
    );
    assert_eq!(st, 503);
    assert_eq!(body["error"], "busy");
    let mut s = conn(port);
    let (st, body) = get_json(&mut s, "/api/status", &[("X-Forwarded-For", "198.51.100.90")], true);
    assert_eq!(st, 503);
    assert_eq!(body["error"], "busy");

    let net = local_status(&n)["net"].clone();
    assert_eq!(net["refused_too_many"], 1);
    assert_eq!(net["refused_banned"], 2);
    assert_eq!(net["refused_busy"], 3, "each 503 busy request must count exactly once");
    // only the two 200 /api/status callers (.42 and .100) counted; banned and busy callers were excluded
    assert_eq!(net["inbound_api"], 2);
    assert_eq!(net["inbound_p2p"], 0);

    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(target_os = "linux")]
#[test]
fn direct_accept_ban_increments_refused_banned() {
    let (n, dir) = start_node("accept-ban", "127.0.0.1", false, vec![], vec![], NetLimits::default(), false);
    assert!(n.guard.add_points("127.0.8.8", n.lim.ban_points));
    let mut s = conn_from([127, 0, 8, 8], n.port());
    let (st, body) = get_json(&mut s, "/api/status", &[], true);
    assert_eq!(st, 403);
    assert_eq!(body["error"], "not_allowed");

    let net = local_status(&n)["net"].clone();
    assert_eq!(net["refused_banned"], 1);
    assert_eq!(net["inbound_api"], 0);

    n.stop();
    let _ = std::fs::remove_dir_all(dir);
}
