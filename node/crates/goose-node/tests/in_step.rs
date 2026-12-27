//! Issue 209: a node that has only just reached a peer must not call itself in step (synced, free to
//! mine) while that peer states a much longer chain. Node policy only: no chain rule is involved.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::jobs::Class;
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

/// Mines one block on the tip at clock `now`.
fn mine(core: &mut Core, now: u64) {
    mine_as(core, [7u8; 32], now);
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

/// Mines `len` blocks, 30 s apart, that both hold.
fn mine_shared(a: &mut Core, b: &mut Core, len: u64) {
    for k in 1..=len {
        let now = GENESIS + 30 * k;
        mine(a, now);
        let bid = a.id_at(a.g0 + k).unwrap().unwrap();
        let blk = a.block(&bid).unwrap().unwrap();
        assert_eq!(b.offer_block(&None, &blk, now).unwrap().status, "accepted");
    }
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

/// `url` answered just now and states `height` with `work`; nothing is held against it.
fn state_of(n: &Node, url: &str, height: u64, work: U512) {
    let mono = n.peers.mono();
    n.peers
        .with(url, |p| {
            p.connected = true;
            p.last_ok = Some(mono);
            (p.empty, p.unbacked) = (0, 0);
            p.claim = Some((height, work));
        })
        .expect("the peer is known");
    n.heard();
}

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

/// Every peer's word is looked at, not only that of the peer that states the most work: a chain well ahead of ours
/// is seen, whatever another peer states beside it.
#[test]
fn a_longer_chain_is_seen_beside_a_peer_that_states_more_work() {
    const OTHER: &str = "http://127.0.0.1:8470";
    let (n, d) = bare("louder");
    n.peers.add_named(OTHER).unwrap();
    let tip = n.tip().height;
    let far = tip + BEHIND_BLOCKS;
    for (longer, louder) in [(PEER, OTHER), (OTHER, PEER)] {
        for low in [0, tip, far - 1] {
            state_of(&n, longer, far, U512::from_u64(1_000_000_000));
            state_of(&n, louder, low, U512::from_u64(u64::MAX));
            assert!(n.behind_peers() && !n.in_step(), "{louder} states more work at height {low}");
            // the longer chain no longer counts: the other peer's word alone holds nothing back
            n.peers.with(longer, |p| p.empty = 1);
            assert!(n.in_step(), "{longer} showed nothing for its chain");
            state_of(&n, longer, far, U512::from_u64(1_000_000_000));
            n.peers.with(longer, |p| p.unbacked = NetLimits::default().claim_tries);
            assert!(n.in_step(), "{longer} refused its headers too often");
            // more height from one peer and more work from another are not a longer chain
            state_of(&n, longer, far, U512::ZERO);
            assert!(n.in_step(), "no peer states both");
        }
    }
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
    let (stop, seen) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let watcher = {
        let (b, stop, seen) = (b.clone(), stop.clone(), seen.clone());
        std::thread::spawn(move || {
            let mut bad = Vec::new();
            while !stop.load(Ordering::SeqCst) {
                // the height is read AFTER the verdict: blocks only arrive, so a later read can only be higher
                let in_step = b.in_step();
                let h = b.tip().height;
                if in_step {
                    seen.store(true, Ordering::SeqCst);
                    if h + BEHIND_BLOCKS <= top {
                        bad.push(h);
                    }
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            bad
        })
    };
    let end = Instant::now() + Duration::from_secs(30);
    while b.tip().height < top && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(b.tip().height, top, "the fresh node caught up");
    // after the catch-up the node must come to be in step. The watcher says so: were this thread to look for itself,
    // it could stop the watcher between two of its looks, before the watcher saw what this thread had just seen
    while !seen.load(Ordering::SeqCst) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    stop.store(true, Ordering::SeqCst);
    let bad = watcher.join().unwrap();
    assert!(bad.is_empty(), "in step while at heights {bad:?} of {top}");
    assert!(seen.load(Ordering::SeqCst), "the node never came to be in step after catching up");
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
    passing_on(port, move |k, _| k <= refuse)
}

/// Passes every request on to the node at `port`. `refuse` is called with the number (from 1) of each request to
/// `locate`, and how many requests for headers came so far, before it is passed on; where it says so, the answer
/// is 429 instead.
fn passing_on(port: u16, mut refuse: impl FnMut(u32, u32) -> bool + Send + 'static) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let mine = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut locates, mut headers) = (0, 0);
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 8192];
            let k = s.read(&mut buf).unwrap_or(0);
            if buf[..k].starts_with(b"POST /p2p/locate") {
                locates += 1;
                if refuse(locates, headers) {
                    let _ = s.write_all(b"HTTP/1.1 429 X\r\nContent-Type: application/json\r\nContent-Length: 12\r\nConnection: close\r\n\r\n{\"ok\":false}");
                    continue;
                }
            } else if buf[..k].starts_with(b"GET /p2p/headers") {
                headers += 1;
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

/// More work than any chain of these tests has.
const LOUD: &str = "999999999999999999999999999999";

/// A peer that states the next (height, work) of `claims` at each `info`, over and over. Every other request is
/// passed on to the node at `port`, or refused with 429 if there is none.
fn stating_peer(p: &Params, claims: Vec<(u64, &'static str)>, port: Option<u16>) -> String {
    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&goose_node::net::node::versions_hash(p));
    let zero = "00".repeat(32);
    let refuse = stalling_peer(p, Refusal::Status(429), false);
    let to = port.unwrap_or_else(|| refuse.rsplit(':').next().unwrap().parse().unwrap());
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let mine = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut claims = claims.into_iter().cycle();
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 8192];
            let k = s.read(&mut buf).unwrap_or(0);
            if buf[..k].starts_with(b"GET /p2p/info") {
                let (h, w) = claims.next().unwrap();
                let body = format!("{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"{h}\",\"tip\":\"{zero}\",\"work\":\"{w}\",\"time\":\"{GENESIS}\"}}");
                let head = format!("HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all((head + &body).as_bytes());
                continue;
            }
            std::thread::spawn(move || {
                let Ok(mut up) = std::net::TcpStream::connect(("127.0.0.1", to)) else { return };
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

/// A node far behind does not say it is in step while it catches up, also beside a peer that passes on real
/// headers and blocks but states a low height with more work than anybody. Once it has caught up it is in step,
/// with that peer still there.
#[test]
fn a_node_far_behind_is_never_in_step_beside_a_peer_that_states_more_work() {
    let (a, da, at) = serving("loud-serve", 80);
    let db = dir("loud-fresh");
    let loud = stating_peer(&a.params, vec![(0, LOUD)], Some(a.port()));
    let honest = format!("http://127.0.0.1:{}", a.port());
    let fast = NetLimits { sync_every: 0.05, claim_seconds: 600.0, ..NetLimits::default() };
    let b = Node::new(open(&db), fast, opts(vec![honest.clone(), loud], false, at), None).unwrap();
    b.start();
    let top = a.tip().height;
    let end = Instant::now() + Duration::from_secs(30);
    let (mut early, mut looks) = (Vec::new(), 0);
    loop {
        // before the honest peer has answered, nobody has stated a longer chain
        let told = b.peers.with(&honest, |p| p.claim.is_some()).unwrap();
        // the height is read after the verdict: blocks only arrive
        let in_step = b.in_step();
        let h = b.tip().height;
        if told {
            looks += 1;
            if in_step && h + BEHIND_BLOCKS <= top {
                early.push(h);
            }
        }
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
    println!("in step while behind in {} of {looks} looks", early.len());
    assert!(early.is_empty(), "in step in {} of {looks} looks, first at height {} of {top}", early.len(), early[0]);
}

/// Words alone hold block building back for `claim_seconds` in all: one peer, or several at once with every kind of
/// claim, each taking its words back before they stop counting. A node that is not behind builds again after that,
/// and goes on building while the peers go on stating.
#[test]
fn peers_that_only_state_a_longer_chain_get_one_time_budget_together() {
    const BUDGET: f64 = 2.0;
    let quiet = (0, "0");
    let kinds = [
        vec![(99_999, "999999999999999999"), quiet, quiet],
        vec![(99_999, LOUD), quiet],
        vec![(0, LOUD), (99_999, "888888888888888888"), quiet],
        vec![(50, "777777777777777777"), (0, LOUD), quiet],
        vec![quiet, (99_999, "999999999999999999")],
        vec![quiet, quiet, (1_000, "666666666666666666")],
    ];
    for several in [false, true] {
        let d = dir(&format!("budget-{several}"));
        let mut c = open(&d);
        for k in 1..=10 {
            mine(&mut c, GENESIS + 30 * k);
        }
        let used = if several { &kinds[..] } else { &kinds[..1] };
        let peers = used.iter().map(|k| stating_peer(&c.params, k.clone(), None)).collect();
        let lim = NetLimits { sync_every: 0.05, claim_seconds: BUDGET, ..NetLimits::default() };
        let n = Node::new(c, lim, opts(peers, false, GENESIS + 30 * 10 + 5), None).unwrap();
        n.start();
        let builds = |n: &Arc<Node>| {
            let m = n.clone();
            n.with_core(30.0, move |core| Ok(m.ready_to_build(core))).unwrap()
        };
        let (mut held, mut last) = (0.0, Instant::now());
        let end = last + Duration::from_secs(60);
        while !n.sync.as_ref().unwrap().claims_spent() && Instant::now() < end {
            let behind = n.behind_peers();
            let now = Instant::now();
            if behind {
                held += (now - last).as_secs_f64();
            }
            last = now;
            std::thread::sleep(Duration::from_millis(2));
        }
        println!("several: {several}, held back for {held:.2} s of {BUDGET} s");
        assert!(n.sync.as_ref().unwrap().claims_spent(), "several: {several}: the time was never counted");
        // six budgets would be 12 s: room for a busy PC, and still far from one budget for each peer
        assert!(held < BUDGET + 4.0, "several: {several}: held back for {held:.2} s");
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            assert!(!n.behind_peers(), "several: {several}: held back after the time was up");
            assert!(builds(&n), "several: {several}: no block building after the time was up");
            std::thread::sleep(Duration::from_millis(2));
        }
        n.stop();
        let _ = std::fs::remove_dir_all(&d);
    }
    assert_eq!(NetLimits::default().claim_seconds, 60.0);
    assert_eq!(NetLimits::default().claim_checking_seconds, 600.0);
}

/// A fork deeper than a page of headers (found by SidGrip, community PR #74). `locate` offers blocks 1, 2, 4, ...
/// apart going down, so its answer can land more than a page below the fork: the first page would then be blocks
/// both nodes hold, and the node used to stay on its weaker branch for good. It now offers blocks spread through
/// that gap until it has found the fork.
#[test]
fn a_fork_deeper_than_a_page_of_headers_still_syncs() {
    let (da, db) = (dir("deep-fork-honest"), dir("deep-fork-weak"));
    let mut ca = open(&da);
    let mut cb = open(&db);
    mine_shared(&mut ca, &mut cb, 21);
    // B: a weak 16-block branch (height 37, far apart). Its locate offers heights 37, 36, 34, 30, 22, 6 and 0;
    // 22 is already on its own branch, so A answers 6: 16 blocks below the next offer, more than B's page of 12.
    let base = GENESIS + 30 * 21;
    for k in 1..=16 {
        mine_as(&mut cb, [0xbb; 32], base + 3600 * k);
    }
    // A: a heavier 19-block branch (height 40, 30 s apart)
    for k in 1..=19 {
        mine_as(&mut ca, [0xaa; 32], base + 30 * k);
    }
    assert!(ca.tip.work > cb.tip.work);
    let at = base + 3600 * 16 + 30;
    let (want_h, want_id) = (ca.tip.height, ca.tip.id);
    let a = Node::new(ca, NetLimits::default(), opts(vec![], true, at), None).unwrap();
    a.start();
    let url = format!("http://127.0.0.1:{}", a.port());
    let paged = NetLimits { sync_every: 0.05, headers_max: 12, ..NetLimits::default() };
    let b = Node::new(cb, paged, opts(vec![url], false, at), None).unwrap();
    b.start();
    let end = Instant::now() + Duration::from_secs(20);
    while !(b.tip().id == want_id && b.in_step()) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!((b.tip().height, b.tip().id), (want_h, want_id), "B stayed on its weaker branch");
    assert!(b.in_step());
    b.stop();
    a.stop();
    let _ = std::fs::remove_dir_all(&da);
    let _ = std::fs::remove_dir_all(&db);
}

/// The other direction (found by SidGrip, community PR #188): the node with more work sends its headers to a peer
/// that asks nobody. The peer takes a branch only if one page of it has more work than its own, so the page must
/// start at the fork and not at blocks both hold.
#[test]
fn a_longer_branch_is_pushed_over_a_fork_that_lies_between_two_offered_blocks() {
    let (da, db) = (dir("push-ours"), dir("push-theirs"));
    let (mut ca, mut cb) = (open(&da), open(&db));
    mine_shared(&mut ca, &mut cb, 25);
    // A's locate offers heights 44, 43, 41, 37, 29, 13 and 0, and B answers 13. A page of 16 headers from 14 on holds
    // 4 blocks of A's branch, less work than the 10 of B's.
    for k in 26..=44 {
        mine_as(&mut ca, [0xaa; 32], GENESIS + 30 * k);
    }
    for k in 26..=35 {
        mine_as(&mut cb, [0xbb; 32], GENESIS + 30 * k);
    }
    let at = GENESIS + 30 * 44 + 5;
    let want = (ca.tip.height, ca.tip.id);
    let paged = NetLimits { sync_every: 0.05, headers_max: 16, rate_post: 1000.0, ..NetLimits::default() };
    let b = Node::new(cb, paged.clone(), opts(vec![], true, at), None).unwrap();
    b.start();
    let url = format!("http://127.0.0.1:{}", b.port());
    let a = Node::new(ca, paged, opts(vec![url], false, at), None).unwrap();
    a.start();
    let end = Instant::now() + Duration::from_secs(20);
    while b.tip().id != want.1 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!((b.tip().height, b.tip().id), want, "the peer stayed on its shorter branch");
    a.stop();
    b.stop();
    let _ = std::fs::remove_dir_all(&da);
    let _ = std::fs::remove_dir_all(&db);
}

/// A peer that states the chain `info` says and records every request for a run of blocks. It gives none.
fn blocks_recorder(p: &Params, info: (u64, String, String), runs: Arc<Mutex<Vec<String>>>) -> String {
    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&goose_node::net::node::versions_hash(p));
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 8192];
            let k = s.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..k]).to_string();
            let path = head.split(' ').nth(1).unwrap_or("").to_string();
            let (code, body) = if path.starts_with("/p2p/info") {
                let (h, tip, w) = &info;
                (200, format!("{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"{h}\",\"tip\":\"{tip}\",\"work\":\"{w}\",\"time\":\"{GENESIS}\"}}"))
            } else if path.starts_with("/p2p/blocks?") {
                runs.lock().unwrap().push(path);
                (200, "{\"ok\":true,\"blocks\":[]}".to_string())
            } else if path.starts_with("/p2p/block?") {
                (404, "{\"ok\":false}".to_string())
            } else {
                (200, "{\"ok\":true,\"headers\":[],\"txs\":[],\"snapshot\":null}".to_string())
            };
            let _ = s.write_all(
                format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// The run of bodies starts where the branch with the most work does (found by SidGrip, community PR #188). The node
/// holds the headers of two branches that both lack bodies: one of 11 blocks, of which it holds the first 4 bodies,
/// and a lower one of 7. The peer states the node's own tip, so it only serves bodies. The first run must start
/// at the heavier branch (its fifth block), not at the lowest block missing. The peer gives nothing for it, as a peer
/// on the lighter branch would, so a second run must start at the lowest block missing.
#[test]
fn the_run_of_bodies_starts_on_the_branch_with_the_most_work() {
    let (dx, dy, dd) = (dir("run-light"), dir("run-heavy"), dir("run-node"));
    let (mut cx, mut cy, mut cd) = (open(&dx), open(&dy), open(&dd));
    mine_shared(&mut cx, &mut cy, 1);
    let first = cx.block(&cx.id_at(cx.g0 + 1).unwrap().unwrap()).unwrap().unwrap();
    assert_eq!(cd.offer_block(&None, &first, GENESIS + 30).unwrap().status, "accepted");
    for k in 2..=8 {
        mine_as(&mut cx, [0x11; 32], GENESIS + 30 * k);
    }
    for k in 2..=12 {
        mine_as(&mut cy, [0x22; 32], GENESIS + 30 * k);
    }
    assert!(cy.tip.work > cx.tip.work);
    let (light, heavy) = (chain_of(&cx), chain_of(&cy));
    // the node holds the first four bodies of the heavy branch and only the headers of the rest and of the light one
    for blk in &heavy.1[1..5] {
        let at = GENESIS + 30 * 5;
        assert_eq!(cd.offer_block(&None, blk, at).unwrap().status, "accepted");
    }
    let tip = (cd.tip.height, goose_node::hex(&cd.tip.id), cd.tip.work.to_decimal());
    let g0 = cd.g0;
    let runs: Arc<Mutex<Vec<String>>> = Arc::default();
    let url = blocks_recorder(&cd.params.clone(), tip, runs.clone());
    let at = GENESIS + 30 * 20;
    let peer = Some(url.clone());
    assert_eq!(cd.offer_headers(&peer, &light.0[1..], at).unwrap().status, "accepted");
    assert_eq!(cd.offer_headers(&peer, &heavy.0[5..], at).unwrap().status, "accepted");
    let fast = NetLimits { sync_every: 0.05, ..NetLimits::default() };
    let n = Node::new(cd, fast, opts(vec![url], false, at), None).unwrap();
    n.start();
    let end = Instant::now() + Duration::from_secs(20);
    while runs.lock().unwrap().len() < 2 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    n.stop();
    let asked = runs.lock().unwrap().clone();
    assert!(!asked.is_empty(), "the node never asked for a run of blocks");
    assert!(asked[0].starts_with(&format!("/p2p/blocks?from={}&", g0 + 6)), "the first run was {}", asked[0]);
    let second = asked.get(1).expect("no second run after the first gave nothing");
    assert!(second.starts_with(&format!("/p2p/blocks?from={}&", g0 + 2)), "the second run was {second}");
    for d in [&dx, &dy, &dd] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// With no branch that has more work than the tip, the first body the core names may sit in the middle of a
/// branch (found by a blind review of SidGrip's change). The run must then start at the lowest block asked. The node
/// holds the headers of two branches that both lack bodies: a higher one whose headers came first (blocks 6 to 11)
/// and a lower one (blocks 1 to 7). Both had more work than the tip when they came, but the node's own chain has
/// overtaken them since.
#[test]
fn the_run_of_bodies_starts_at_the_lowest_block_when_no_branch_has_more_work() {
    let (dx, dy, dd) = (dir("low-x"), dir("low-y"), dir("low-node"));
    let (mut cx, mut cy, mut cd) = (open(&dx), open(&dy), open(&dd));
    for k in 1..=7 {
        mine_as(&mut cx, [0x11; 32], GENESIS + 30 * k);
    }
    mine_shared(&mut cd, &mut cy, 5);
    for k in 6..=11 {
        mine_as(&mut cy, [0x22; 32], GENESIS + 30 * k);
    }
    let (low, high) = (chain_of(&cx), chain_of(&cy));
    let at = GENESIS + 30 * 20;
    let peer = Some("http://peer.test".to_string());
    assert_eq!(cd.offer_headers(&peer, &high.0[5..], at).unwrap().status, "accepted");
    assert_eq!(cd.offer_headers(&peer, &low.0, at).unwrap().status, "accepted");
    for k in 6..=14 {
        mine_as(&mut cd, [0x33; 32], GENESIS + 30 * k);
    }
    assert!(cd.tip.work > cy.tip.work && cd.tip.work > cx.tip.work);
    let tip = (cd.tip.height, goose_node::hex(&cd.tip.id), cd.tip.work.to_decimal());
    let g0 = cd.g0;
    let runs: Arc<Mutex<Vec<String>>> = Arc::default();
    let url = blocks_recorder(&cd.params.clone(), tip, runs.clone());
    let fast = NetLimits { sync_every: 0.05, ..NetLimits::default() };
    let n = Node::new(cd, fast, opts(vec![url], false, at), None).unwrap();
    n.start();
    let end = Instant::now() + Duration::from_secs(20);
    while runs.lock().unwrap().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    n.stop();
    let asked = runs.lock().unwrap().first().cloned().expect("the node never asked for a run of blocks");
    assert!(asked.starts_with(&format!("/p2p/blocks?from={}&", g0 + 1)), "the first run was {asked}");
    for d in [&dx, &dy, &dd] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// All blocks of `c` after the first one: their headers and the whole blocks.
fn chain_of(c: &Core) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let len = c.tip.height - c.g0;
    let blocks = (1..=len).map(|k| c.block(&c.id_at(c.g0 + k).unwrap().unwrap()).unwrap().unwrap()).collect();
    (c.headers_from(c.g0 + 1, len).unwrap(), blocks)
}

/// Gives a running node a chain with more work, which it changes to.
fn change_to(n: &Node, chain: &(Vec<Vec<u8>>, Vec<Vec<u8>>), tip: [u8; 32], at: u64) {
    let (hs, bs) = chain.clone();
    let r = n.with_core(60.0, move |c| {
        c.offer_headers(&None, &hs, at)?;
        for blk in &bs {
            c.offer_block(&None, blk, at)?;
        }
        Ok(())
    });
    assert!(r.is_ok(), "the node refused the other chain");
    // the node shows its new tip just after it has answered the call
    let end = Instant::now() + Duration::from_secs(20);
    while n.tip().id != tip {
        assert!(Instant::now() < end, "the node did not change to the other chain");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The node's own chain changes while a peer answers `locate` (found by SidGrip, community PR #188). The block of
/// the answer is then no longer ours, and an honest peer may hold none of the blocks a next round would offer: the
/// node locates again at its next poll and gives the peer no points.
#[test]
fn a_reorg_between_two_rounds_of_locate_gives_an_honest_peer_no_points() {
    let (da, db, dc) = (dir("locate-peer"), dir("locate-node"), dir("locate-other"));
    let (mut ca, mut cb, mut cc) = (open(&da), open(&db), open(&dc));
    mine_shared(&mut ca, &mut cb, 6);
    // B's locate offers heights 35, 34, 32, 28, 20, 4 and 0. A answers 4, so B asks again between 4 and 20.
    for k in 7..=35 {
        mine_as(&mut cb, [0xbb; 32], GENESIS + 30 * k);
    }
    for k in 7..=40 {
        mine_as(&mut ca, [0xaa; 32], GENESIS + 30 * k);
    }
    // the chain B changes to during the first answer: it shares only the first block with A's
    for k in 1..=38 {
        mine_as(&mut cc, [0xcc; 32], GENESIS + 30 * k);
    }
    let at = GENESIS + 30 * 40 + 5;
    let other_tip = cc.tip.id;
    let other = chain_of(&cc);

    let a = Node::new(ca, NetLimits::default(), opts(vec![], true, at), None).unwrap();
    a.start();
    let node: Arc<OnceLock<Arc<Node>>> = Arc::default();
    let locates = Arc::new(AtomicU32::new(0));
    let asked_headers = Arc::new(AtomicU32::new(0));
    let url = {
        let (node, locates, asked_headers) = (node.clone(), locates.clone(), asked_headers.clone());
        passing_on(a.port(), move |k, headers| {
            if k == 1 {
                change_to(node.get().expect("set before the node starts"), &other, other_tip, at);
            } else if k == 2 {
                asked_headers.store(headers, Ordering::SeqCst);
            }
            locates.store(k, Ordering::SeqCst);
            false
        })
    };
    // wide time limits: the chain changes while the request is open, which takes long on a loaded CI runner
    let slow = NetLimits { client_head_seconds: 60.0, client_total_seconds: 90.0, ..NetLimits::default() };
    let paged = NetLimits { sync_every: 0.05, headers_max: 10, ..slow };
    let b = Node::new(cb, paged, opts(vec![url.clone()], false, at), None).unwrap();
    assert!(node.set(b.clone()).is_ok());
    b.start();
    // the third call comes only after the poll with the reorg has ended
    let end = Instant::now() + Duration::from_secs(60);
    while locates.load(Ordering::SeqCst) < 3 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(locates.load(Ordering::SeqCst) >= 3, "the node did not locate again");
    assert_eq!(b.peers.with(&url, |p| p.points), Some(0), "an honest peer got points");
    assert_eq!(asked_headers.load(Ordering::SeqCst), 0, "the poll with the reorg went on from a stale answer");
    b.stop();
    a.stop();
    for d in [&da, &db, &dc] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// The mirror case: the PEER's chain changes between two rounds of `locate`, to one that forks off below its first
/// answer. It then holds none of the blocks of the second round and answers with the first block of the chain,
/// which was not offered. It gets no points, and the node locates again at its next poll and takes the new chain.
/// The poll counts as one that showed nothing, so a peer that only pretends this cannot hold the node back.
#[test]
fn a_peer_whose_chain_changes_between_two_rounds_of_locate_gets_no_points() {
    let (da, db, dc) = (dir("moving-peer"), dir("moving-node"), dir("moving-other"));
    let (mut ca, mut cb, mut cc) = (open(&da), open(&db), open(&dc));
    mine_shared(&mut ca, &mut cb, 6);
    // B's locate offers heights 35, 34, 32, 28, 20, 4 and 0. A answers 4, so B asks again between 4 and 20.
    for k in 7..=35 {
        mine_as(&mut cb, [0xbb; 32], GENESIS + 30 * k);
    }
    for k in 7..=40 {
        mine_as(&mut ca, [0xaa; 32], GENESIS + 30 * k);
    }
    // the chain A changes to before it answers the second round: it shares only the first block with B's
    for k in 1..=42 {
        mine_as(&mut cc, [0xcc; 32], GENESIS + 30 * k);
    }
    let at = GENESIS + 30 * 42 + 5;
    let other_tip = cc.tip.id;
    let other = chain_of(&cc);

    let a = Node::new(ca, NetLimits::default(), opts(vec![], true, at), None).unwrap();
    a.start();
    let node: Arc<OnceLock<Arc<Node>>> = Arc::default();
    // after the poll with the reorg: the peer's points, its polls that showed nothing, header requests so far
    let seen: Arc<OnceLock<(u32, u32, u32)>> = Arc::default();
    let url = {
        let (a, node, seen) = (a.clone(), node.clone(), seen.clone());
        passing_on(a.port(), move |k, headers| {
            if k == 2 {
                change_to(&a, &other, other_tip, at);
            } else if k == 3 {
                let peers = &node.get().expect("set before the node starts").peers;
                let (points, unbacked) = peers.with(&peers.active_urls()[0], |p| (p.points, p.unbacked)).unwrap();
                let _ = seen.set((points, unbacked, headers));
            }
            false
        })
    };
    // wide time limits: the chain changes while the request is open, which takes long on a loaded CI runner
    let slow = NetLimits { client_head_seconds: 60.0, client_total_seconds: 90.0, ..NetLimits::default() };
    let fast = NetLimits { sync_every: 0.05, ..slow };
    let b = Node::new(cb, fast, opts(vec![url.clone()], false, at), None).unwrap();
    assert!(node.set(b.clone()).is_ok());
    b.start();
    let end = Instant::now() + Duration::from_secs(60);
    while b.tip().id != other_tip && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(seen.get(), Some(&(0, 1, 0)), "(points, polls that showed nothing, header requests)");
    assert_eq!(b.tip().id, other_tip, "the node did not take the peer's new chain");
    assert_eq!(b.peers.with(&url, |p| p.points), Some(0), "an honest peer got points");
    b.stop();
    a.stop();
    for d in [&da, &db, &dc] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// A peer that answers every `locate` with the first block and every page with the same full page of headers the
/// node holds backs nothing: the extra `locate` rounds are bounded, and it cannot keep the node out of step.
#[test]
fn a_peer_that_repeats_full_pages_of_known_headers_cannot_hold_the_node_back() {
    let d = dir("liar-full-page");
    let mut c = open(&d);
    for k in 1..=40 {
        mine(&mut c, GENESIS + 30 * k);
    }
    let g0 = c.g0;
    let full_page = c.headers_from(g0 + 1, 12).unwrap();
    let genesis_id = goose_node::hex(&c.id_at(g0).unwrap().unwrap()[..]);
    let p = c.params.clone();
    let url = lying_peer(&p, genesis_id, full_page);
    let fast = NetLimits { sync_every: 0.05, headers_max: 12, ..NetLimits::default() };
    let n = Node::new(c, fast, opts(vec![url], false, GENESIS + 30 * 40 + 5), None).unwrap();
    n.start();
    let end = Instant::now() + Duration::from_secs(15);
    while !n.in_step() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(n.in_step(), "a peer repeating full pages of known headers must not hold the node back");
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

/// A peer that is behind, at the genesis block, and slow to take each block pushed to it (400 ms). It counts them.
fn slow_taker(p: &Params, genesis_id: String, taken: Arc<AtomicU32>) -> String {
    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&goose_node::net::node::versions_hash(p));
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 16384];
            let k = s.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..k]).to_string();
            let path = head.split(' ').nth(1).unwrap_or("").to_string();
            let body = if path.starts_with("/p2p/info") {
                format!("{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"0\",\"tip\":\"{genesis_id}\",\"work\":\"0\",\"time\":\"{GENESIS}\"}}")
            } else if path.starts_with("/p2p/locate") {
                format!("{{\"ok\":true,\"id\":\"{genesis_id}\",\"height\":\"0\"}}")
            } else if path.starts_with("/p2p/headers") {
                "{\"ok\":true,\"status\":\"accepted\",\"want\":[]}".to_string()
            } else if path.starts_with("/p2p/block") {
                std::thread::sleep(Duration::from_millis(400));
                taken.fetch_add(1, Ordering::SeqCst);
                "{\"ok\":true,\"status\":\"accepted\"}".to_string()
            } else {
                "{\"ok\":true,\"txs\":[],\"snapshot\":null}".to_string()
            };
            let _ = s.write_all(
                format!("HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// Found by SidGrip, community PR #189. A node that helps its only peer catch up posts one block after the other
/// and hears nothing else from it. Every answer to a block is the peer answering, so it keeps the node "heard":
/// after 60 s of a long push the node would say it has no peer, stop building blocks and show no peers.
#[test]
fn a_long_push_to_a_slow_peer_keeps_the_node_hearing_it() {
    let d = dir("push-heard");
    let mut c = open(&d);
    for k in 1..=6 {
        mine(&mut c, GENESIS + 30 * k);
    }
    let genesis_id = goose_node::hex(&c.id_at(c.g0).unwrap().unwrap()[..]);
    let p = c.params.clone();
    let taken = Arc::new(AtomicU32::new(0));
    let url = slow_taker(&p, genesis_id, taken.clone());
    // Silence counts after 1.5 s: less than the 6 * 400 ms the push takes, far more than one block takes.
    let lim = NetLimits { sync_every: 0.05, silence_seconds: 1.5, ..NetLimits::default() };
    let n = Node::new(c, lim, opts(vec![url], false, GENESIS + 30 * 6 + 5), None).unwrap();
    n.start();
    let end = Instant::now() + Duration::from_secs(15);
    let mut lost_while_pushing = false;
    while taken.load(Ordering::SeqCst) < 6 && Instant::now() < end {
        if taken.load(Ordering::SeqCst) > 0 && !n.heard_recently() {
            lost_while_pushing = true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(taken.load(Ordering::SeqCst) >= 6, "the peer was not given its blocks");
    assert!(!lost_while_pushing, "the node lost its peer while it was posting blocks to it");
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

/// Keep short Control jobs queued so the Blocks jobs proceed at the queue's starvation interval.
fn slow_block_jobs<'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    n: &'scope Node,
    end: Instant,
    done: impl Fn(&Core) -> bool + Copy + Send + 'static,
) {
    for _ in 0..2 {
        scope.spawn(move || {
            while Instant::now() < end {
                let waiting = n.run(Class::Control, move |c| {
                    if done(c) {
                        return Ok(false);
                    }
                    std::thread::sleep(Duration::from_millis(25));
                    Ok(true)
                });
                if !matches!(waiting, Ok(true)) {
                    break;
                }
            }
        });
    }
}

/// A peer's claim must stay fresh while its headers are checked, even if a peer at our tip keeps answering.
#[test]
fn checking_a_long_page_keeps_the_ahead_peers_claim_fresh() {
    const BLOCKS: u64 = 224;
    const SILENCE: f64 = 1.0;
    let (ahead, da, at) = serving("slow-check-ahead", BLOCKS);
    let (idle, di, _) = serving("slow-check-idle", 0);
    let ahead_url = format!("http://127.0.0.1:{}", ahead.port());
    let idle_url = format!("http://127.0.0.1:{}", idle.port());
    let dn = dir("slow-check-node");
    let core = open(&dn);
    let before_checking = core.pow_checks();
    let all_checked = before_checking + BLOCKS;
    let limits = NetLimits { sync_every: 0.05, silence_seconds: SILENCE, starve_seconds: 0.25, ..NetLimits::default() };
    let n = Node::new(core, limits, opts(vec![], false, at), None).unwrap();
    n.start();
    let sync = n.sync.as_ref().unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let mut first_answer = None;
    let mut checked_past_silence = false;
    let mut in_step_while_checking = false;
    std::thread::scope(|scope| {
        slow_block_jobs(scope, &n, end, move |c| c.pow_checks() >= all_checked);
        n.peers.add_named(&ahead_url).unwrap();
        sync.wake();
        while Instant::now() < end {
            let probe = n.clone();
            let (checks, sampled_at, heard, in_step) = n
                .run(Class::Control, move |c| {
                    Ok((c.pow_checks(), probe.peers.mono(), probe.heard_recently(), probe.in_step()))
                })
                .unwrap();
            if checks >= all_checked {
                break;
            }
            if let Some(answered) = first_answer {
                if checks > before_checking {
                    in_step_while_checking |= in_step;
                    checked_past_silence |= sampled_at - answered > SILENCE && heard;
                }
            } else if let Some(answered) = n.peers.with(&ahead_url, |p| p.last_ok).flatten() {
                // Start the second peer after the ahead claim is known, so it cannot let us mine at startup.
                first_answer = Some(answered);
                n.peers.add_named(&idle_url).unwrap();
                sync.wake();
            }
        }
    });

    let tip = ahead.tip().id;
    while n.tip().id != tip && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    let caught_up = n.tip().id == tip;
    n.stop();
    idle.stop();
    ahead.stop();
    for d in [&da, &di, &dn] {
        let _ = std::fs::remove_dir_all(d);
    }
    assert!(checked_past_silence, "the second peer must keep the node hearing peers past the first answer's freshness");
    assert!(!in_step_while_checking, "the node reported in step before it had checked all headers");
    assert!(caught_up, "the node did not take the longer chain");
}

/// A peer's claim must stay fresh while its blocks are taken, even if a peer at our tip keeps answering.
#[test]
fn taking_blocks_keeps_the_ahead_peers_claim_fresh() {
    const BLOCKS: u64 = 36;
    const SILENCE: f64 = 1.0;
    let (ahead, da, at) = serving("slow-blocks-ahead", BLOCKS);
    let (idle, di, _) = serving("slow-blocks-idle", 0);
    let ahead_url = format!("http://127.0.0.1:{}", ahead.port());
    let idle_url = format!("http://127.0.0.1:{}", idle.port());
    let dn = dir("slow-blocks-node");
    let core = open(&dn);
    let start = core.tip.height;
    let top = ahead.tip().height;
    let limits = NetLimits { sync_every: 0.05, silence_seconds: SILENCE, starve_seconds: 0.06, ..NetLimits::default() };
    let n = Node::new(core, limits, opts(vec![], false, at), None).unwrap();
    n.start();
    let sync = n.sync.as_ref().unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let mut idle_started = false;
    let mut first_block = None;
    let mut took_past_silence = false;
    let mut premature = None;
    std::thread::scope(|scope| {
        slow_block_jobs(scope, &n, end, move |c| c.tip.height >= top);
        n.peers.add_named(&ahead_url).unwrap();
        sync.wake();
        while Instant::now() < end {
            let probe = n.clone();
            let (h, sampled_at, heard, in_step) = n
                .run(Class::Control, move |c| {
                    Ok((c.tip.height, probe.peers.mono(), probe.heard_recently(), probe.in_step()))
                })
                .unwrap();
            if h + BEHIND_BLOCKS <= top && in_step {
                premature.get_or_insert(h);
            }
            if h == top {
                break;
            }
            // The second peer can start answering once the ahead peer has made its claim.
            if !idle_started && n.peers.with(&ahead_url, |p| p.claim.is_some()) == Some(true) {
                n.peers.add_named(&idle_url).unwrap();
                idle_started = true;
                sync.wake();
            }
            if h > start {
                // Time starts after header checking, once the first body has been accepted.
                let began = *first_block.get_or_insert(sampled_at);
                took_past_silence |= h + BEHIND_BLOCKS <= top && sampled_at - began > SILENCE && heard;
            }
        }
    });
    let caught_up = n.tip().id == ahead.tip().id;
    n.stop();
    idle.stop();
    ahead.stop();
    for d in [&da, &di, &dn] {
        let _ = std::fs::remove_dir_all(d);
    }
    assert!(took_past_silence, "blocks must still be coming past the silence limit while the node hears peers");
    assert!(premature.is_none(), "in step at height {premature:?} of {top}");
    assert!(caught_up, "the node did not take the longer chain");
}

/// Issue #53 (item 2): the checking pause and claim budget expire while a header page is still
/// mid-check, so the node can report in step even with the check stalled.
#[test]
fn stalled_header_check_cannot_freeze_claim_budget_forever() {
    use std::sync::mpsc;

    use goose_node::net::jobs::CoreHooks;
    use goose_node::Fault;

    struct HoldCheck {
        node: Arc<Node>,
        partial: std::ops::Range<u64>,
        held: mpsc::Sender<bool>,
        release: Mutex<Option<mpsc::Receiver<()>>>,
    }

    impl CoreHooks for HoldCheck {
        fn on_tick(&self, _: &mut Core) -> Result<(), Fault> {
            Ok(())
        }

        fn on_refresh(&self, _: &mut Core) {}

        fn after_job(&self, core: &mut Core) {
            if !self.partial.contains(&core.pow_checks()) {
                return;
            }
            let Some(release) = self.release.lock().unwrap().take() else {
                return;
            };
            let started_held = self.node.heard_recently() && self.node.behind_peers();
            if self.held.send(started_held).is_ok() {
                let _ = release.recv_timeout(Duration::from_secs(25));
            }
        }

        fn on_fault(&self, fault: &Fault) {
            self.node.on_fault(fault);
        }
    }

    const BLOCKS: u64 = 64;
    let (ahead, da, at) = serving("stalled-check-ahead", BLOCKS);
    let url = format!("http://127.0.0.1:{}", ahead.port());
    let dn = dir("stalled-check-node");
    let core = open(&dn);
    let before = core.pow_checks();
    let limits = NetLimits {
        sync_every: 0.05,
        claim_seconds: 3.0,
        claim_checking_seconds: 1.0,
        ..NetLimits::default()
    };
    let minimum = Duration::from_secs_f64(limits.claim_seconds + limits.claim_checking_seconds);
    let initial = open(&dn.join("initial"));
    let start = Instant::now();
    let end = start + Duration::from_secs(20);
    let n = Node::new(initial, limits, opts(vec![url], false, at), None).unwrap();
    let sync = n.sync.as_ref().unwrap();

    let (held_tx, held_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::sync_channel(0);
    let hooks = Arc::new(HoldCheck {
        node: n.clone(),
        partial: before + 1..before + BLOCKS,
        held: held_tx,
        release: Mutex::new(Some(release_rx)),
    });
    // Keep the node's initial genesis view and drive its jobs with a hook that runs between every pair of jobs.
    // The hook holds the core before the next header slice can run, even if that slice is already queued.
    let worker = n.clone();
    let thread = std::thread::spawn(move || worker.jobs.run(core, hooks));
    sync.start(&n);
    sync.wake();

    let started_held = held_rx.recv_timeout(end.saturating_duration_since(Instant::now()));
    let spent_at = if matches!(started_held, Ok(true)) {
        loop {
            if Instant::now() >= end {
                break None;
            }
            if sync.claims_spent() {
                break Some(start.elapsed());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    } else {
        None
    };
    let in_step = n.in_step();

    // A successful rendezvous confirms the hook was still holding the core when we sampled in_step.
    let released = started_held.is_ok() && release_tx.send(()).is_ok();
    drop(release_tx);
    n.stop();
    let joined = thread.join().is_ok();
    ahead.stop();
    for d in [&da, &dn] {
        let _ = std::fs::remove_dir_all(d);
    }

    assert!(joined && released, "the core did not stay held between header slices");
    assert!(matches!(started_held, Ok(true)), "the ahead claim should initially hold the node back");
    let elapsed = spent_at.expect("stalled header check froze the claim budget past its cap");
    assert!(in_step, "node was still out of step after the claim budget expired");
    assert!(elapsed >= minimum, "claim budget expired before the checking pause could be honored ({elapsed:?})");
}

// ------------------------------------------------------------ measurement only, never merged

struct Seen {
    /// samples in which the node said "in step" while headers were still unchecked
    wrong: u32,
    /// of those, samples in which the ahead peer's last answer was still within the silence limit
    wrong_while_fresh: u32,
    /// the oldest the ahead peer's answer got before and after the first checked header
    age_before: f64,
    age_after: f64,
    caught_up: bool,
}

/// `checking_a_long_page_keeps_the_ahead_peers_claim_fresh`, with the silence limit and the wait of each header job
/// (`starve_seconds`) given, and the age of the ahead peer's answer written down.
fn probe(name: &str, silence: f64, starve: f64) -> Seen {
    const BLOCKS: u64 = 224;
    let (ahead, da, at) = serving(&format!("{name}-ahead"), BLOCKS);
    let (idle, di, _) = serving(&format!("{name}-idle"), 0);
    let ahead_url = format!("http://127.0.0.1:{}", ahead.port());
    let idle_url = format!("http://127.0.0.1:{}", idle.port());
    let dn = dir(&format!("{name}-node"));
    let core = open(&dn);
    let before = core.pow_checks();
    let all = before + BLOCKS;
    let limits = NetLimits { sync_every: 0.05, silence_seconds: silence, starve_seconds: starve, ..NetLimits::default() };
    let n = Node::new(core, limits, opts(vec![], false, at), None).unwrap();
    n.start();
    let sync = n.sync.as_ref().unwrap();
    let end = Instant::now() + Duration::from_secs(40);
    let mut s = Seen { wrong: 0, wrong_while_fresh: 0, age_before: 0.0, age_after: 0.0, caught_up: false };
    let mut second = false;
    std::thread::scope(|scope| {
        slow_block_jobs(scope, &n, end, move |c| c.pow_checks() >= all);
        n.peers.add_named(&ahead_url).unwrap();
        sync.wake();
        while Instant::now() < end {
            let (p, url) = (n.clone(), ahead_url.clone());
            let (checks, age, in_step, spent) = n
                .run(Class::Control, move |c| {
                    // The answer is read before `in_step` and the clock after it: an age within the limit then
                    // means that `in_step` left out a claim that was still fresh.
                    let last = p.peers.with(&url, |q| q.last_ok).flatten();
                    let in_step = p.in_step();
                    let age = last.map(|t| p.peers.mono() - t);
                    Ok((c.pow_checks(), age, in_step, p.sync.as_ref().unwrap().claims_spent()))
                })
                .unwrap();
            if checks >= all {
                break;
            }
            let Some(age) = age else { continue };
            if !second {
                n.peers.add_named(&idle_url).unwrap();
                sync.wake();
                second = true;
            }
            if checks > before {
                s.age_after = s.age_after.max(age);
            } else {
                s.age_before = s.age_before.max(age);
            }
            if checks > before && in_step {
                if s.wrong == 0 {
                    println!("PROBE {name}: in step with {}/{BLOCKS} checked, answer {age:.3} s old, limit {silence} s, budget spent: {spent}", checks - before);
                }
                s.wrong += 1;
                s.wrong_while_fresh += u32::from(age <= silence);
            }
        }
    });
    let tip = ahead.tip().id;
    while n.tip().id != tip && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    s.caught_up = n.tip().id == tip;
    n.stop();
    idle.stop();
    ahead.stop();
    for d in [&da, &di, &dn] {
        let _ = std::fs::remove_dir_all(d);
    }
    println!(
        "PROBE {name}: limit {silence} s, jobs wait {starve} s: wrong {} (fresh {}), oldest answer before the first check {:.3} s, after {:.3} s, caught up {}",
        s.wrong, s.wrong_while_fresh, s.age_before, s.age_after, s.caught_up
    );
    s
}

/// As the test runs it: whatever goes wrong must be the 1 s limit running out, never a fresh claim left out.
#[test]
fn probe_as_is() {
    let s = probe("as-is", 1.0, 0.25);
    assert_eq!(s.wrong_while_fresh, 0);
    assert!(s.caught_up);
}

/// Header jobs that wait longer than the limit bring the failure every time, on every computer.
#[test]
fn probe_slow_jobs() {
    let s = probe("slow-jobs", 1.0, 1.2);
    assert!(s.wrong > 0 && s.wrong_while_fresh == 0);
    assert!(s.caught_up);
}

/// The same slow jobs with the real limit of 60 s: never in step too early.
#[test]
fn probe_slow_jobs_real_limit() {
    let s = probe("slow-jobs-real-limit", 60.0, 1.2);
    assert_eq!(s.wrong, 0);
    assert!(s.caught_up);
}

/// Both real settings: 60 s and 2 s.
#[test]
fn probe_real_settings() {
    let d = NetLimits::default();
    let s = probe("real-settings", d.silence_seconds, d.starve_seconds);
    assert_eq!(s.wrong, 0);
    assert!(s.caught_up);
}
