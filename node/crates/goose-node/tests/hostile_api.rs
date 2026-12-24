//! The answers of a node: `/api/` on a node that is not public answers only requests that name this
//! PC, the budget of large answers is taken before the work that makes them, and a web page may read
//! every answer under `/api/` and `/pool/` and none under `/local/`.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::jobs::Class;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::net::server::ProxyNet;
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;

fn params() -> Arc<Params> {
    let tp = vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-hostile-api-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(dir: &Path) -> Core {
    Core::open(params(), dir, None, &[], U512::ZERO, Limits::default()).unwrap()
}

/// Mines one block on the tip at clock `now` and gives it to the core.
fn mine(core: &mut Core, now: u64) {
    let p = core.params.clone();
    let t = core.template([0x11; 32], &[], now, 0).unwrap();
    let (h, b) = (t.header.unwrap(), t.body.unwrap());
    let mut hdr = h.clone();
    hdr.extend_from_slice(&[0u8; 8]);
    let mut target = [0u8; 32];
    target.copy_from_slice(&hdr[50..82]);
    let mut nonce = 0u64;
    loop {
        hdr[186..194].copy_from_slice(&nonce.to_le_bytes());
        if pow::meets_target(&pow::pow_hash(&p, &hdr), &target) {
            break;
        }
        nonce += 1;
    }
    let mut blk = hdr;
    blk.extend_from_slice(&b);
    assert_eq!(core.offer_block(&None, &blk, now).unwrap().status, "accepted");
}

fn node(core: Core, public: bool, lim: NetLimits) -> Arc<Node> {
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public,
        peers: vec![],
        proxies: vec![ProxyNet::parse("127.0.0.1").unwrap()], // a test may say whom a request comes from
        allow_private: true,
        origins: vec![],
        alone: true,
        discovery: false,
        start_sync: false,
        clock_offset: 0,
    };
    let n = Node::new(core, lim, opts, None).unwrap();
    n.start();
    n
}

/// One GET with the given `Host`; the HTTP status and the whole answer.
fn get(port: u16, path: &str, host: &str) -> (u16, String) {
    ask(port, &format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"))
}

/// One request as written; the HTTP status and the whole answer.
fn ask(port: u16, req: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    (out.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), out)
}

#[test]
fn a_private_node_answers_api_only_to_a_host_that_names_this_pc() {
    let d = dir("host");
    let n = node(open(&d), false, NetLimits::default());
    let port = n.port();
    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("LocalHost:{port}"),
    ] {
        assert_eq!(get(port, "/api/status", &host).0, 200, "{host}");
    }
    for host in [
        format!("rebound.example:{port}"),
        "rebound.example".to_string(),
        format!("127.0.0.1:{}", port.wrapping_add(1)),
        String::new(),
    ] {
        let (st, body) = get(port, "/api/status", &host);
        assert_eq!(st, 403, "{host}: {body}");
    }
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_private_node_answers_api_to_the_loopback_address_it_listens_on() {
    let d = dir("listen");
    let opts = Options {
        host: "127.0.0.2".into(),
        port: 0,
        public: false,
        peers: vec![],
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: true,
        discovery: false,
        start_sync: false,
        clock_offset: 0,
    };
    let n = Node::new(open(&d), NetLimits::default(), opts, None).unwrap();
    n.start();
    let port = n.port();
    let mut s = TcpStream::connect(("127.0.0.2", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let req = format!("GET /api/status HTTP/1.1\r\nHost: 127.0.0.2:{port}\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
}

#[test]
fn a_public_node_answers_api_to_any_host() {
    let d = dir("public");
    let n = node(open(&d), true, NetLimits::default());
    let port = n.port();
    assert_eq!(get(port, "/api/status", "node.example").0, 200);
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

const OPEN: &str = "\r\nAccess-Control-Allow-Origin: *\r\n";

#[test]
fn a_page_may_read_every_answer_under_api_and_pool_and_none_under_local() {
    let d = dir("pages");
    let n = node(open(&d), true, NetLimits::default());
    let port = n.port();
    // a page's post: text/plain with an Origin, as a browser sends it without asking first
    let post = |path: &str, body: &str| {
        ask(
            port,
            &format!(
                "POST {path} HTTP/1.1\r\nHost: h\r\nOrigin: https://page.example\r\nContent-Type: text/plain\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        )
    };
    for (st, a) in [
        (200, get(port, "/api/status", "h")),
        (200, post("/api/tx", r#"{"tx":"00"}"#)), // a send the node refuses: the page reads why
        (400, post("/api/tx", "{")),
        (400, get(port, "/api/history", "h")),
        (400, post("/api/status", "{}")),
        (404, get(port, "/api/nothing", "h")),
        (404, get(port, "/api/explorer/overview", "h")), // this node is no explorer server
        (404, get(port, "/pool/stats", "h")), // this node is no pool
        (404, post("/pool/hello", "{}")),
    ] {
        assert_eq!(a.0, st, "{}", a.1);
        assert!(a.1.contains(OPEN), "{}", a.1);
    }
    for (st, a) in [
        (200, get(port, "/p2p/info", "h")),
        (403, get(port, "/local/status", &format!("127.0.0.1:{port}"))),
        (404, get(port, "/local/nothing", "h")),
        (404, get(port, "/api", "h")),
        (404, get(port, "/", "h")),
    ] {
        assert_eq!(a.0, st, "{}", a.1);
        assert!(!a.1.to_ascii_lowercase().contains("access-control"), "{}", a.1);
    }
    n.stop();

    // on the PC's own node, with its secret: answered, and still not for a page
    let n = node(open(&d), false, NetLimits::default());
    let port = n.port();
    let a = ask(
        port,
        &format!(
            "GET /local/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Goose-Token: {}\r\nConnection: close\r\n\r\n",
            n.local_token
        ),
    );
    assert_eq!(a.0, 200, "{}", a.1);
    assert!(!a.1.to_ascii_lowercase().contains("access-control"), "{}", a.1);
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn what_a_page_posts_costs_its_visitor_no_points() {
    let d = dir("pages-points");
    let n = node(open(&d), true, NetLimits::default());
    let post = |path: &str, from: &str, origin: &str| {
        let body = r#"{"tx":"00"}"#;
        let (port, len) = (n.port(), body.len());
        let head = format!("POST {path} HTTP/1.1\r\nHost: h\r\nX-Forwarded-For: {from}\r\n{origin}");
        ask(port, &format!("{head}Content-Length: {len}\r\nConnection: close\r\n\r\n{body}"))
    };
    let page = "Origin: https://page.example\r\n";
    for (path, st) in [("/api/tx", 200), ("/p2p/tx", 403)] {
        let a = post(path, "203.0.113.1", page);
        assert_eq!(a.0, st, "{path}: {}", a.1);
    }
    assert_eq!(n.guard.points("203.0.113.1"), 0);
    // a program that posts the same is counted as before
    for (path, from) in [("/api/tx", "203.0.113.2"), ("/p2p/tx", "198.51.100.3")] {
        assert_eq!(post(path, from, "").0, 200, "{path}");
        assert!(n.guard.points(from) > 0, "{path}");
    }
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_page_may_read_that_it_was_refused_for_asking_too_fast_or_too_much() {
    let d = dir("pages-refused");
    // one read a second, no burst: the second read is refused
    let lim = NetLimits { rate_read: 1.0, burst_factor: 1.0, ..NetLimits::default() };
    let n = node(open(&d), true, lim);
    assert_eq!(get(n.port(), "/api/status", "h").0, 200);
    let a = get(n.port(), "/api/status", "h");
    assert_eq!(a.0, 429, "{}", a.1);
    assert!(a.1.contains(OPEN), "{}", a.1);
    let a = get(n.port(), "/local/status", "h");
    assert_eq!(a.0, 429, "{}", a.1);
    assert!(!a.1.to_ascii_lowercase().contains("access-control"), "{}", a.1);
    n.stop();
    // no room for any answer
    let lim = NetLimits { answer_per_addr: 10, ..NetLimits::default() };
    let n = node(open(&d), true, lim);
    let a = get(n.port(), "/api/status", "h");
    assert_eq!(a.0, 503, "{}", a.1);
    assert!(a.1.contains(OPEN), "{}", a.1);
    n.stop();
    // a node that is not public refuses a page (403), and no page may read its answers, that one included
    let n = node(open(&d), false, NetLimits::default());
    let port = n.port();
    let own = format!("GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    for (st, origin) in [(403, "Origin: https://page.example\r\n"), (200, "")] {
        let a = ask(port, &format!("{own}{origin}Connection: close\r\n\r\n"));
        assert_eq!(a.0, st, "{}", a.1);
        assert!(!a.1.to_ascii_lowercase().contains("access-control"), "{}", a.1);
    }
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn large_answers_over_the_budget_are_refused_before_the_work() {
    let d = dir("budget");
    let mut c = open(&d);
    for k in 1..=20 {
        mine(&mut c, GENESIS + 30 * k);
    }
    let bytes = 100_000u64;
    // room for one large answer of one address at a time, and beside it room for the five short
    // refusals (about 250 bytes each) even when all five are written at once
    let lim = NetLimits {
        answer_per_addr: 2 * bytes as usize + 4096 + 4000,
        ..NetLimits::default()
    };
    let n = node(c, true, lim);
    let port = n.port();
    // The core thread is held until five answers are back, so every request below asks for its room
    // while the core is held and one of them already has it. With the room taken before the work,
    // five are refused at once and the sixth gets it when the core is let go. Without that, fewer than
    // five come back while the core is held, the hold gives up after its time and the counts below
    // fail. No sleep decides which request comes when.
    let (back_tx, back_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
    let n2 = n.clone();
    let hold = std::thread::spawn(move || {
        n2.run(Class::Control, move |_| {
            let _ = held_tx.send(());
            let _ = go_rx.recv_timeout(Duration::from_secs(20));
            Ok(())
        })
    });
    held_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("the core thread is held");
    let asks: Vec<_> = (0..6)
        .map(|_| {
            let back = back_tx.clone();
            std::thread::spawn(move || {
                let a = get(port, &format!("/p2p/blocks?from=1&bytes={bytes}"), "node.example");
                let _ = back.send(());
                a
            })
        })
        .collect();
    let mut while_held = 0;
    while while_held < 5 && back_rx.recv_timeout(Duration::from_secs(20)).is_ok() {
        while_held += 1;
    }
    let _ = go_tx.send(());
    let answers: Vec<(u16, String)> = asks.into_iter().map(|t| t.join().unwrap()).collect();
    hold.join().unwrap().unwrap();
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    let ok = answers.iter().filter(|a| a.0 == 200).count();
    let before = answers
        .iter()
        .filter(|a| a.0 == 503 && a.1.contains("large answers"))
        .count();
    let after = answers
        .iter()
        .filter(|a| a.0 == 503 && !a.1.contains("large answers"))
        .count();
    // one answer had the room; the others, asked while it waited for the core, were refused before
    // the core read any block for them, and none was refused after its work was done
    assert_eq!(
        while_held, 5,
        "five answers came back while the core was held: {answers:?}"
    );
    assert_eq!(ok, 1, "{answers:?}");
    assert_eq!(before, answers.len() - 1, "{answers:?}");
    assert_eq!(after, 0, "{answers:?}");
}

#[test]
fn the_stats_call_answers_the_numbers_of_the_day_as_text_and_takes_no_arguments() {
    let d = dir("stats");
    let n = node(open(&d), false, NetLimits::default());
    let port = n.port();
    let host = format!("127.0.0.1:{port}");
    let (st, body) = get(port, "/api/stats", &host);
    assert_eq!(st, 200, "{body}");
    let v: serde_json::Value = serde_json::from_str(body.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    for k in ["sent_today", "fees_today", "burned_today", "burned_all", "dev_balance", "active_addresses_today"] {
        assert!(v[k].is_string(), "{k}: {v}");
    }
    assert_eq!(v["complete"], serde_json::json!(true));
    assert_eq!(v["dev_share"], serde_json::json!(true), "a goosecoin-3 network keeps the dev share");
    assert_eq!(get(port, "/api/stats?x=1", &host).0, 400);
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}
