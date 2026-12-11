//! Issue 209: a node that has only just reached a peer must not call itself in step (synced, free to
//! mine) while that peer states a much longer chain. Node policy only: no chain rule is involved.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options, BEHIND_BLOCKS};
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
    let d = std::env::temp_dir().join(format!("goose-in-step-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(dir: &Path) -> Core {
    Core::open(params(), dir, None, &[], U512::ZERO, Limits::default()).unwrap()
}

/// Mines one block on the tip at clock `now` for `miner`.
fn mine_as(core: &mut Core, miner: [u8; 32], now: u64) {
    let p = core.params.clone();
    let t = core.template(miner, &[], now, 0).unwrap();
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

/// Mines one block on the tip at clock `now`.
fn mine(core: &mut Core, now: u64) {
    mine_as(core, [7u8; 32], now);
}

fn opts(peers: Vec<String>, alone: bool, at: u64) -> Options {
    let real = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: alone,
        peers,
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone,
        discovery: false,
        start_sync: !alone,
        clock_offset: at as i64 - real as i64,
    }
}

/// A node with no peer thread: its peers are filled in by hand.
fn bare(name: &str) -> (Arc<Node>, PathBuf) {
    let d = dir(name);
    let core = open(&d);
    let o = opts(vec!["http://127.0.0.1:9".into()], false, GENESIS + 10);
    let o = Options { start_sync: false, ..o };
    (Node::new(core, NetLimits::default(), o, None).unwrap(), d)
}

const PEER: &str = "http://127.0.0.1:9";

/// The peer answered just now and states `height` with a lot of work.
fn state(n: &Node, height: u64, work: u64, empty: u32) {
    let mono = n.peers.mono();
    n.peers
        .with(PEER, |p| {
            p.connected = true;
            p.last_ok = Some(mono);
            p.empty = empty;
            p.claim = Some((height, U512::from_u64(work)));
        })
        .expect("the peer is known");
    n.heard();
}

#[test]
fn a_peer_with_a_much_longer_chain_keeps_the_node_not_in_step() {
    let (n, d) = bare("longer");
    assert!(!n.in_step(), "nobody has answered yet");
    state(&n, 9_100, u64::MAX, 0);
    assert!(
        n.heard_recently(),
        "the peer answered, which was all the old check looked at"
    );
    assert!(n.behind_peers());
    assert!(!n.in_step(), "a stale tip must not count as synced");
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_peer_a_block_or_two_ahead_does_not_count_as_behind() {
    let (n, d) = bare("near");
    let tip = n.tip();
    state(&n, tip.height + BEHIND_BLOCKS - 1, u64::MAX, 0);
    assert!(n.in_step(), "a block found elsewhere a moment ago is not catching up");
    state(&n, tip.height + BEHIND_BLOCKS, u64::MAX, 0);
    assert!(!n.in_step());
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_peer_that_claims_more_and_shows_nothing_does_not_hold_the_node_back() {
    let (n, d) = bare("empty");
    state(&n, 9_100, u64::MAX, 1);
    assert!(
        n.in_step(),
        "a lying peer must not be able to stop mining by words alone"
    );
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_peer_with_less_work_never_counts() {
    let (n, d) = bare("less");
    // more height but less work than the tip's: not a chain to catch up to
    state(&n, 9_100, 0, 0);
    assert!(n.in_step());
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

/// The reproduction from issue 209 over real HTTP: a fresh node syncs from a node that holds a longer
/// chain. At no moment may it report in step while it is still short of that chain.
#[test]
fn a_fresh_node_is_never_in_step_before_it_holds_the_peers_chain() {
    const LEN: u64 = 80;
    let (da, db) = (dir("serve"), dir("fresh"));
    let mut c = open(&da);
    for k in 1..=LEN {
        mine(&mut c, GENESIS + 30 * k);
    }
    let at = GENESIS + 30 * LEN + 5;
    let a = Node::new(c, NetLimits::default(), opts(vec![], true, at), None).unwrap();
    a.start();
    let url = format!("http://127.0.0.1:{}", a.port());
    let fast = NetLimits {
        sync_every: 0.05,
        ..NetLimits::default()
    };
    let b = Node::new(open(&db), fast, opts(vec![url], false, at), None).unwrap();
    b.start();

    let top = a.tip().height;
    let stop = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (b, stop) = (b.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut bad = Vec::new();
            let mut seen_in_step = false;
            while !stop.load(Ordering::SeqCst) {
                // the height is read AFTER the verdict: blocks only arrive, so a later read can only be higher
                let in_step = b.in_step();
                let h = b.tip().height;
                if in_step {
                    seen_in_step = true;
                    if h + BEHIND_BLOCKS <= top {
                        bad.push(h);
                    }
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            (bad, seen_in_step)
        })
    };
    let end = Instant::now() + Duration::from_secs(30);
    while b.tip().height < top && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(b.tip().height, top, "the fresh node caught up");
    // after the catch-up the node must come to be in step
    while !b.in_step() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    stop.store(true, Ordering::SeqCst);
    let (bad, seen) = watcher.join().unwrap();
    assert!(bad.is_empty(), "in step while at heights {bad:?} of {top}");
    assert!(seen, "the node never came to be in step after catching up");
    b.stop();
    a.stop();
    let _ = std::fs::remove_dir_all(&da);
    let _ = std::fs::remove_dir_all(&db);
}

/// A peer that states a huge chain and answers every request for headers with headers our node already holds.
fn lying_peer(p: &Params, genesis_id: String, mine: Vec<Vec<u8>>) -> String {
    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&goose_node::net::node::versions_hash(p));
    let g0 = p.genesis_height;
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 8192];
            let k = s.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..k]).to_string();
            let zero = "00".repeat(32);
            let body = if head.starts_with("GET /p2p/info") {
                format!("{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"99999\",\"tip\":\"{zero}\",\"work\":\"999999999999999999\",\"time\":\"{GENESIS}\"}}")
            } else if head.starts_with("POST /p2p/locate") {
                format!("{{\"ok\":true,\"id\":\"{genesis_id}\",\"height\":\"{g0}\"}}")
            } else if head.starts_with("GET /p2p/headers") {
                let hs: Vec<String> = mine.iter().map(|h| format!("\"{}\"", goose_node::hex(h))).collect();
                format!("{{\"ok\":true,\"headers\":[{}]}}", hs.join(","))
            } else {
                "{\"ok\":false}".to_string()
            };
            let _ = s.write_all(
                format!("HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// Review of the first fix: a peer that states a huge chain but only ever hands back headers the node already
/// holds backs nothing, so it must not keep the node out of step for good.
#[test]
fn a_peer_that_serves_only_known_headers_cannot_hold_the_node_back() {
    let d = dir("liar");
    let mut c = open(&d);
    for k in 1..=10 {
        mine(&mut c, GENESIS + 30 * k);
    }
    let g0 = c.g0;
    let mine_hs = c.headers_from(g0 + 1, 10).unwrap();
    let genesis_id = goose_node::hex(&c.id_at(g0).unwrap().unwrap()[..]);
    let p = c.params.clone();
    let url = lying_peer(&p, genesis_id, mine_hs);
    let fast = NetLimits { sync_every: 0.05, ..NetLimits::default() };
    let n = Node::new(c, fast, opts(vec![url], false, GENESIS + 30 * 10 + 5), None).unwrap();
    n.start();
    let end = Instant::now() + Duration::from_secs(15);
    while !n.in_step() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(n.in_step(), "a peer that only repeats what we hold held the node back");
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

/// How [`stalling_peer`] answers every request other than `info`.
#[derive(Clone, Copy, Debug)]
enum Refusal {
    Status(u16),
    Hangup,
}

/// A peer that states a huge chain at `info` and refuses every other request. With `flip` it states the huge
/// chain only at every third `info`, and an empty one at the others.
fn stalling_peer(p: &Params, how: Refusal, flip: bool) -> String {
    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&goose_node::net::node::versions_hash(p));
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut infos = 0u32;
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 8192];
            let k = s.read(&mut buf).unwrap_or(0);
            let (code, body) = if buf[..k].starts_with(b"GET /p2p/info") {
                infos += 1;
                let (h, w) = if flip && infos % 3 != 1 { ("0", "0") } else { ("99999", "999999999999999999") };
                let zero = "00".repeat(32);
                (200, format!("{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"{h}\",\"tip\":\"{zero}\",\"work\":\"{w}\",\"time\":\"{GENESIS}\"}}"))
            } else {
                match how {
                    Refusal::Status(c) => (c, "{\"ok\":false}".to_string()),
                    Refusal::Hangup => continue,
                }
            };
            let _ = s.write_all(
                format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// A peer that states a huge chain and then is "busy", broken or gone whenever it is asked for a header of it
/// must not stop block building for good.
#[test]
fn a_peer_that_refuses_every_header_request_cannot_hold_the_node_back() {
    for (name, how) in [
        ("429", Refusal::Status(429)),
        ("503", Refusal::Status(503)),
        ("500", Refusal::Status(500)),
        ("hangup", Refusal::Hangup),
    ] {
        let d = dir(&format!("refuses-{name}"));
        let c = open(&d);
        let url = stalling_peer(&c.params.clone(), how, false);
        let fast = NetLimits { sync_every: 0.05, ..NetLimits::default() };
        let n = Node::new(c, fast, opts(vec![url], false, GENESIS + 10), None).unwrap();
        n.start();
        let end = Instant::now() + Duration::from_secs(10);
        while !n.in_step() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(n.in_step(), "{how:?}: a peer that shows no header of its chain held the node back");
        // and it stays so while the peer keeps on stating its chain
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end {
            assert!(n.in_step(), "{how:?}: held back again by the same words");
            std::thread::sleep(Duration::from_millis(5));
        }
        n.stop();
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// A peer that takes its words back before it has refused often enough, and then says them again (as a row of
/// new peers would), gets `claim_seconds` in all, not each time.
#[test]
fn stated_work_that_comes_and_goes_holds_the_node_back_only_for_so_long() {
    let d = dir("flip");
    let c = open(&d);
    let url = stalling_peer(&c.params.clone(), Refusal::Status(429), true);
    let fast = NetLimits { sync_every: 0.05, claim_seconds: 0.3, ..NetLimits::default() };
    let n = Node::new(c, fast, opts(vec![url], false, GENESIS + 10), None).unwrap();
    n.start();
    let end = Instant::now() + Duration::from_secs(20);
    while !n.sync.as_ref().unwrap().claims_spent() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(n.sync.as_ref().unwrap().claims_spent(), "the time was never counted");
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end {
        assert!(n.in_step(), "held back after the time was up");
        std::thread::sleep(Duration::from_millis(2));
    }
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

/// After a few refusals the word of a peer no longer counts, and after `peer_fails` a learned peer rests.
#[test]
fn a_peer_that_keeps_refusing_stops_counting_and_then_rests() {
    let (n, d) = bare("rests");
    let learned = "http://127.0.0.1:8470";
    assert!(n.peers.learn(learned, PEER));
    let mono = n.peers.mono();
    n.peers.with(learned, |p| {
        p.last_ok = Some(mono);
        p.claim = Some((9_100, U512::from_u64(u64::MAX)));
    });
    n.heard();
    let lim = NetLimits::default();
    assert!(n.peers.asked(learned));
    for k in 1..=lim.peer_fails {
        assert_eq!(n.in_step(), k > lim.claim_tries, "before refusal {k}");
        assert_eq!(n.peers.unbacked(learned), k == lim.peer_fails, "refusal {k}");
    }
    assert!(!n.peers.asked(learned), "it rests");
    assert!(n.peers.known_urls().iter().any(|u| u == learned), "and is not forgotten");
    // the last named peer is never dropped for it
    for _ in 0..2 * lim.peer_fails {
        assert!(!n.peers.unbacked(PEER));
    }
    assert!(n.peers.asked(PEER));
    // nor is any other named peer (a built-in seed that is busy at launch)
    let seed = "http://127.0.0.1:8471";
    n.peers.add_named(seed).unwrap();
    for _ in 0..2 * lim.peer_fails {
        assert!(!n.peers.unbacked(seed));
    }
    assert!(n.peers.known_urls().iter().any(|u| u == seed), "a named peer is kept");
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

/// A node with `len` blocks that answers others, and the clock it runs at.
fn serving(name: &str, len: u64) -> (Arc<Node>, PathBuf, u64) {
    let d = dir(name);
    let mut c = open(&d);
    for k in 1..=len {
        mine(&mut c, GENESIS + 30 * k);
    }
    let at = GENESIS + 30 * len + 5;
    let a = Node::new(c, NetLimits::default(), opts(vec![], true, at), None).unwrap();
    a.start();
    (a, d, at)
}

/// Passes every request on to the node at `port`, but answers the first `refuse` requests to `locate` with 429.
fn busy_at_first(port: u16, refuse: u32) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let mine = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut left = refuse;
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 8192];
            let k = s.read(&mut buf).unwrap_or(0);
            if left > 0 && buf[..k].starts_with(b"POST /p2p/locate") {
                left -= 1;
                let _ = s.write_all(b"HTTP/1.1 429 X\r\nContent-Type: application/json\r\nContent-Length: 12\r\nConnection: close\r\n\r\n{\"ok\":false}");
                continue;
            }
            std::thread::spawn(move || {
                let Ok(mut up) = std::net::TcpStream::connect(("127.0.0.1", port)) else { return };
                let _ = up.write_all(&buf[..k]);
                let (mut s2, mut up2) = (s.try_clone().unwrap(), up.try_clone().unwrap());
                std::thread::spawn(move || std::io::copy(&mut s2, &mut up2));
                let _ = std::io::copy(&mut up, &mut s);
                let _ = s.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    format!("http://127.0.0.1:{mine}")
}

/// An honest peer may be busy for a moment: the node still waits for its chain and does not build on a stale tip.
#[test]
fn a_peer_that_is_busy_twice_and_then_shows_its_chain_is_waited_for() {
    let (a, da, at) = serving("busy-serve", 40);
    let db = dir("busy-fresh");
    // a wide time budget: this test is about the refusals, not the time, and a loaded CI runner is slow
    let fast = NetLimits { sync_every: 0.05, claim_seconds: 600.0, ..NetLimits::default() };
    let b = Node::new(open(&db), fast, opts(vec![busy_at_first(a.port(), 2)], false, at), None).unwrap();
    b.start();
    let top = a.tip().height;
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        // the height is read after the verdict: blocks only arrive
        let in_step = b.in_step();
        let h = b.tip().height;
        assert!(!in_step || h + BEHIND_BLOCKS > top, "in step at height {h} of {top}");
        if in_step && h == top {
            break;
        }
        assert!(Instant::now() < end, "at height {h} of {top}, in step: {in_step}");
        std::thread::sleep(Duration::from_micros(200));
    }
    b.stop();
    a.stop();
    let _ = std::fs::remove_dir_all(&da);
    let _ = std::fs::remove_dir_all(&db);
}

/// With a refusing peer beside an honest one, the node catches up from the honest one and is then in step.
#[test]
fn a_node_catches_up_and_comes_in_step_beside_a_refusing_peer() {
    let (a, da, at) = serving("beside-serve", 40);
    let db = dir("beside-fresh");
    let liar = stalling_peer(&a.params, Refusal::Status(429), false);
    let fast = NetLimits { sync_every: 0.05, ..NetLimits::default() };
    let honest = format!("http://127.0.0.1:{}", a.port());
    let b = Node::new(open(&db), fast, opts(vec![liar, honest], false, at), None).unwrap();
    b.start();
    let top = a.tip().height;
    let end = Instant::now() + Duration::from_secs(30);
    while !(b.tip().height == top && b.in_step()) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(b.tip().height, top, "caught up from the honest peer");
    assert!(b.in_step(), "the refusing peer held the node back");
    b.stop();
    a.stop();
    let _ = std::fs::remove_dir_all(&da);
    let _ = std::fs::remove_dir_all(&db);
}

/// When `locate`'s exponential backoff lands more than one header batch below the fork point, the first
/// page of headers is entirely `known`. `catch_up` must advance to the next page instead of marking the
/// honest peer `empty` and staying stranded on a weaker chain.
#[test]
fn a_deep_fork_behind_an_all_known_header_page_still_syncs() {
    let (da, db) = (dir("deep-fork-honest"), dir("deep-fork-weak"));
    let mut ca = open(&da);
    let mut cb = open(&db);
    // Shared base of 21 blocks (30 s apart) on both nodes.
    let g0 = ca.g0;
    for k in 1..=21 {
        let now = GENESIS + 30 * k;
        mine_as(&mut ca, [7u8; 32], now);
        let bid = ca.id_at(g0 + k).unwrap().unwrap();
        let blk = ca.block(&bid).unwrap().unwrap();
        assert_eq!(cb.offer_block(&None, &blk, now).unwrap().status, "accepted");
    }
    // Node B sits on a 16-block weak branch (height 37, timestamps far apart so difficulty falls).
    // `locate_ids` from height 37 offers [37, 36, 34, 30, 22, 6, 0]: height 22 diverges, so `locate`
    // answers height 6 (`frm = 7`). With `headers_max = 12`, page 1 is heights 7..=18 (all `known`).
    let base_t = GENESIS + 30 * 21;
    for k in 1..=16 {
        mine_as(&mut cb, [0xbb; 32], base_t + 3600 * k);
    }
    // Node A has a heavier 19-block honest branch (height 40, normal 30 s spacing).
    for k in 1..=19 {
        mine_as(&mut ca, [0xaa; 32], base_t + 30 * k);
    }
    assert!(ca.tip.work > cb.tip.work, "honest branch must outweigh weak branch");
    let at = base_t + 3600 * 16 + 30;
    let want_id = ca.tip.id;
    let want_h = ca.tip.height;
    let a = Node::new(ca, NetLimits::default(), opts(vec![], true, at), None).unwrap();
    a.start();
    let url = format!("http://127.0.0.1:{}", a.port());
    let paged = NetLimits {
        sync_every: 0.05,
        headers_max: 12,
        ..NetLimits::default()
    };
    let b = Node::new(cb, paged, opts(vec![url], false, at), None).unwrap();
    b.start();

    let end = Instant::now() + Duration::from_secs(20);
    while !(b.tip().id == want_id && b.in_step()) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        (b.tip().height, b.tip().id),
        (want_h, want_id),
        "node stayed stranded instead of paginating past the all-known header page"
    );
    assert!(b.in_step(), "node should be in step after catching up");
    b.stop();
    a.stop();
    let _ = std::fs::remove_dir_all(&da);
    let _ = std::fs::remove_dir_all(&db);
}

/// A lying peer that serves a full batch of `known` headers on every request (repeating them instead of
/// advancing to new heights) still fails to back its claim and must not hold the node out of step.
#[test]
fn a_peer_that_repeats_full_known_pages_cannot_hold_the_node_back() {
    let d = dir("liar-full-page");
    let mut c = open(&d);
    for k in 1..=12 {
        mine(&mut c, GENESIS + 30 * k);
    }
    let g0 = c.g0;
    let full_page = c.headers_from(g0 + 1, 12).unwrap();
    let genesis_id = goose_node::hex(&c.id_at(g0).unwrap().unwrap()[..]);
    let p = c.params.clone();
    let url = lying_peer(&p, genesis_id, full_page);
    let fast = NetLimits {
        sync_every: 0.05,
        headers_max: 12,
        ..NetLimits::default()
    };
    let n = Node::new(c, fast, opts(vec![url], false, GENESIS + 30 * 12 + 5), None).unwrap();
    n.start();
    let end = Instant::now() + Duration::from_secs(15);
    while !n.in_step() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        n.in_step(),
        "a peer repeating full pages of known headers must not hold the node back"
    );
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}
