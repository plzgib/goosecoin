//! Peer discovery under a hostile teacher: one host cannot fill the learned table or take the
//! outgoing slots, honest peers are kept and come back, and what the sync keeps for each peer
//! shrinks when the peer goes.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{versions_hash, Node, Options};
use goose_node::net::peers::Peers;
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::params::Params;

const ATTACKER: &str = "203.0.113.7";

fn honest(i: usize) -> String {
    format!("http://{}.1.1.1:8470", 20 + i)
}

/// The address a peer URL names (they are all literal addresses here).
fn ip_of(u: &str) -> String {
    u.trim_start_matches("http://").split(':').next().unwrap().to_string()
}

/// Every peer that is asked answers (only an asked peer can).
fn answer_asked(peers: &Peers) {
    for u in peers.active_urls() {
        if !u.contains("seed.example") {
            peers.ok(&u, Some(&ip_of(&u)));
        }
    }
}

/// Learns 40 honest addresses (a few from each of ten teachers); the ones that are asked answer.
fn table_with_honest(lim: NetLimits) -> Peers {
    let peers = Peers::new(lim, false, 0);
    peers.add_named("https://seed.example").unwrap();
    for i in 0..40 {
        assert!(peers.learn(&honest(i), &format!("http://teacher{}.example", i / 4)));
    }
    answer_asked(&peers);
    peers
}

fn at_attacker(urls: &[String]) -> usize {
    urls.iter().filter(|u| u.contains(ATTACKER)).count()
}

#[test]
fn one_host_cannot_fill_the_learned_table() {
    let peers = table_with_honest(NetLimits::default());
    let before = peers.known_urls().len();
    // 400 ports of one host, all from one teacher
    let mut taken = 0;
    for port in 10000..10400 {
        if peers.learn(&format!("http://{ATTACKER}:{port}"), &format!("http://{ATTACKER}:8470")) {
            taken += 1;
        }
    }
    // a few ports of one host, never hundreds; and the default port is always welcome
    assert!(taken <= 2, "{taken} ports of one host were taken");
    assert!(peers.learn(&format!("http://{ATTACKER}:8470"), "http://other-teacher.example"));
    let known = peers.known_urls();
    assert!(at_attacker(&known) <= 3);
    assert_eq!(known.len(), before + at_attacker(&known));
    for i in 0..40 {
        assert!(known.contains(&honest(i)), "honest peer {i} was pushed out");
    }
}

#[test]
fn one_teacher_teaches_only_a_few() {
    let peers = table_with_honest(NetLimits::default());
    let mut taken = 0;
    for i in 0..300usize {
        let u = format!("http://{}.{}.9.9:8470", 100 + i / 100, i % 100);
        if peers.learn(&u, "http://bad-teacher.example") {
            taken += 1;
        }
    }
    assert!(taken <= NetLimits::default().peers_per_source, "{taken} addresses from one teacher");
}

#[test]
fn a_short_outage_leaves_honest_peers_in_the_slots() {
    let peers = table_with_honest(NetLimits::default());
    for port in 10000..10400 {
        peers.learn(&format!("http://{ATTACKER}:{port}"), &format!("http://{ATTACKER}:8470"));
    }
    // the honest peers that are asked now fail five times in a row
    for u in peers.active_urls() {
        if u.contains("seed.example") {
            continue;
        }
        for _ in 0..5 {
            peers.fail(&u, 0);
        }
    }
    let asked = peers.active_urls();
    assert!(at_attacker(&asked) <= 1, "{asked:?}");
    let good = asked.iter().filter(|u| u.contains(".1.1.1:")).count();
    assert!(good >= 6, "only {good} honest peers asked: {asked:?}");
    assert!(asked.iter().any(|u| u.contains("seed.example")));
}

/// Hostile teachers fill the free slots while the honest peers are down; once the honest peers
/// rest no longer, they come back before any stranger, round after round.
#[test]
fn honest_peers_that_answered_return_after_every_outage() {
    let lim = NetLimits { peer_rest_seconds: 0.0, ..NetLimits::default() };
    let peers = table_with_honest(lim);
    for s in 0..3 {
        for i in 0..8 {
            peers.learn(&format!("http://{}.{}.7.7:8470", 100 + s, i), &format!("http://bad{s}.example"));
        }
    }
    let proven: Vec<String> = peers.active_urls().into_iter().filter(|u| u.contains(".1.1.1:")).collect();
    for round in 0..8 {
        for u in peers.active_urls() {
            if !u.contains("seed.example") {
                for _ in 0..5 {
                    peers.fail(&u, 0);
                }
            }
        }
        peers.take_due(peers.mono());
        let asked = peers.active_urls();
        let good = asked.iter().filter(|u| u.contains(".1.1.1:")).count();
        assert!(good >= 6, "round {round}: only {good} honest peers asked: {asked:?}");
    }
    let known = peers.known_urls();
    assert!(proven.iter().all(|u| known.contains(u)), "a peer that answered was forgotten");
}

#[test]
fn a_resting_peer_comes_back_when_its_time_is_up() {
    let lim = NetLimits { peer_rest_seconds: 0.3, ..NetLimits::default() };
    let peers = table_with_honest(lim);
    let first = peers.active_urls().into_iter().find(|u| u.contains(".1.1.1:")).unwrap();
    for _ in 0..5 {
        peers.fail(&first, 0);
    }
    peers.take_due(peers.mono());
    assert!(!peers.active_urls().contains(&first));
    std::thread::sleep(Duration::from_millis(400));
    // a peer that answered is asked before the strangers that took its slot... once a slot is free
    for u in peers.active_urls() {
        if u.contains("seed.example") {
            continue;
        }
        for _ in 0..5 {
            peers.fail(&u, 0);
        }
    }
    peers.take_due(peers.mono());
    assert!(peers.active_urls().contains(&first), "{:?}", peers.active_urls());
}

/// Strangers that keep answering must not keep the slots for good: peers that answered before and
/// have rested take them back.
#[test]
fn rested_honest_peers_take_their_slots_back_from_strangers() {
    let lim = NetLimits { peer_rest_seconds: 0.3, ..NetLimits::default() };
    let peers = Peers::new(lim, false, 0);
    peers.add_named("https://seed.example").unwrap();
    // seven honest peers, all asked, all answered
    for i in 0..7 {
        assert!(peers.learn(&honest(i), &format!("http://teacher{}.example", i / 4)));
    }
    answer_asked(&peers);
    for s in 0..3 {
        for i in 0..8 {
            peers.learn(&format!("http://{}.{}.7.7:8470", 100 + s, i), &format!("http://bad{s}.example"));
        }
    }
    // the honest peers that are asked go offline for a while
    for u in peers.active_urls() {
        if !u.contains("seed.example") {
            for _ in 0..5 {
                peers.fail(&u, 0);
            }
        }
    }
    // the strangers take the free slots and answer
    answer_asked(&peers);
    let asked = peers.active_urls();
    assert!(asked.iter().filter(|u| u.contains(".7.7:")).count() >= 6, "{asked:?}");
    std::thread::sleep(Duration::from_millis(400));
    peers.take_due(peers.mono());
    let asked = peers.active_urls();
    let good = asked.iter().filter(|u| u.contains(".1.1.1:")).count();
    assert!(good >= 6, "only {good} honest peers back: {asked:?}");
    assert!(asked.iter().any(|u| u.contains("seed.example")));
    // the peers that were pushed out are reported, so that the core can be told
    assert!(!peers.take_evicted().is_empty());
}

/// One returning peer takes one slot, not every slot of the learned peers that answered.
#[test]
fn one_returning_peer_pushes_out_at_most_one() {
    let lim = NetLimits { peer_rest_seconds: 0.2, ..NetLimits::default() };
    let peers = Peers::new(lim, false, 0);
    peers.add_named("https://seed.example").unwrap();
    for i in 0..40 {
        assert!(peers.learn(&honest(i), &format!("http://teacher{}.example", i / 4)));
    }
    answer_asked(&peers);
    let before = peers.active_urls();
    let resting = before.iter().find(|u| !u.contains("seed.example")).unwrap().clone();
    for _ in 0..5 {
        peers.fail(&resting, 0);
    }
    // a stranger takes the free slot and answers
    answer_asked(&peers);
    std::thread::sleep(Duration::from_millis(300));
    peers.take_due(peers.mono());
    let gone = peers.take_evicted();
    assert!(gone.len() <= 1, "{gone:?}");
    let after = peers.active_urls();
    assert!(after.contains(&resting));
    for u in before.iter().filter(|u| **u != resting) {
        assert!(gone.contains(u) || after.contains(u), "{u} was pushed out");
    }
    assert_eq!(before.iter().filter(|u| !after.contains(u)).count(), 0, "{before:?} {after:?}");
    // and nothing more happens later
    peers.take_due(peers.mono());
    assert!(peers.take_evicted().is_empty());
}

#[test]
fn a_literal_address_is_linked_to_names_reached_at_it() {
    let peers = Peers::new(NetLimits::default(), false, 0);
    peers.add_named("https://seed.example").unwrap();
    for port in [9001, 9002] {
        let u = format!("http://b.example:{port}");
        assert!(peers.learn(&u, "http://t1.example"));
        peers.ok(&u, Some("198.51.100.9"));
    }
    assert!(!peers.learn("http://198.51.100.9:9003", "http://t2.example"));
}

#[test]
fn a_main_chain_table_welcomes_its_own_port_and_counts_the_test_port() {
    use goose_node::net::peers::{MAIN_PORT, TEST_PORT};
    let peers = Peers::new(NetLimits::default(), false, 0).with_default_port(MAIN_PORT);
    peers.add_named("https://seed.example").unwrap();
    // two other ports of one host (ports_per_host), then no more
    assert!(peers.learn(&format!("http://{ATTACKER}:10000"), "http://t1.example"));
    assert!(peers.learn(&format!("http://{ATTACKER}:10001"), "http://t2.example"));
    assert!(!peers.learn(&format!("http://{ATTACKER}:10002"), "http://t3.example"));
    // the test chain's port is just another port here; the main port is always welcome
    assert!(!peers.learn(&format!("http://{ATTACKER}:{TEST_PORT}"), "http://t4.example"));
    assert!(peers.learn(&format!("http://{ATTACKER}:{MAIN_PORT}"), "http://t5.example"));
}

#[test]
fn a_node_expects_its_peers_on_its_networks_port() {
    for (net, port) in [("goosecoin-main-rehearsal", 8475), ("goosecoin-3-test", 8470)] {
        let dir = std::env::temp_dir().join(format!("goose-hostile-peers-{}-port-{net}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = Arc::new(Params::new(test_values(net, &[], None).unwrap()).unwrap());
        let core = Core::open(p, &dir, None, &[], U512::ZERO, Limits::default()).unwrap();
        let node = Node::new(core, NetLimits::default(), opts(vec![]), Some(&dir)).unwrap();
        assert_eq!(node.peers.default_port(), port, "{net}");
        drop(node);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_peer_on_another_chain_is_not_learned_again_for_a_long_time() {
    let lim = NetLimits { peer_retry_seconds: 0.0, ..NetLimits::default() };
    let peers = Peers::new(lim, false, 0);
    peers.add_named("https://seed.example").unwrap();
    let url = "http://30.1.1.1:8470";
    assert!(peers.learn(url, "http://teacher.example"));
    peers.mark_other_chain(url);
    assert!(!peers.learn(url, "http://teacher2.example"));
}

#[test]
fn ports_are_counted_by_address_once_it_is_known() {
    let peers = Peers::new(NetLimits::default(), false, 0);
    peers.add_named("https://seed.example").unwrap();
    assert!(peers.learn("http://a.example:9001", "http://t1.example"));
    peers.ok("http://a.example:9001", Some("198.51.100.9"));
    assert!(peers.learn("http://198.51.100.9:9002", "http://t1.example"));
    peers.ok("http://198.51.100.9:9002", Some("198.51.100.9"));
    // the name and the address are one host: two other ports are used up
    assert!(!peers.learn("http://a.example:9003", "http://t2.example"));
}

#[test]
fn one_asked_peer_for_each_address() {
    let peers = Peers::new(NetLimits::default(), false, 0);
    peers.add_named("https://seed.example").unwrap();
    for i in 0..6 {
        let u = format!("http://name{i}.example:8470");
        peers.learn(&u, &format!("http://teacher{}.example", i / 4));
        // all the names turn out to be the same machine
        peers.ok(&u, Some("198.51.100.9"));
    }
    let same = peers.active_urls().iter().filter(|u| u.contains("name")).count();
    assert_eq!(same, 1, "{:?}", peers.active_urls());
}

#[test]
fn replacements_are_spread_over_networks() {
    let peers = Peers::new(NetLimits::default(), false, 0);
    peers.add_named("https://seed.example").unwrap();
    // ten peers in one /16 first, then three elsewhere
    let crowd: Vec<String> = (0..10).map(|i| format!("http://198.51.{i}.5:8470")).collect();
    let others: Vec<String> = (0..3).map(|i| format!("http://{}.9.9.9:8470", 60 + i)).collect();
    for (i, u) in crowd.iter().chain(others.iter()).enumerate() {
        assert!(peers.learn(u, &format!("http://teacher{i}.example")));
    }
    let asked = peers.active_urls();
    for u in asked.iter().filter(|u| u.contains("198.51.")).take(3) {
        for _ in 0..5 {
            peers.fail(u, 0);
        }
    }
    let asked = peers.active_urls();
    for u in &others {
        assert!(asked.contains(u), "{u} should be asked now: {asked:?}");
    }
}

#[test]
fn an_address_that_never_answered_cannot_push_out_one_that_did() {
    let lim = NetLimits { peers_known: 20, ..NetLimits::default() };
    let peers = Peers::new(lim, false, 0);
    for i in 0..20 {
        assert!(peers.learn(&honest(i), &format!("http://teacher{}.example", i / 4)));
    }
    answer_asked(&peers);
    // one that answered then fails for a while: it rests, but stays known
    let resting = peers.active_urls()[0].clone();
    for _ in 0..5 {
        peers.fail(&resting, 0);
    }
    assert!(!peers.active_urls().contains(&resting));
    for i in 0..300usize {
        let u = format!("http://{}.{}.7.7:8470", 100 + i / 100, i % 100);
        peers.learn(&u, &format!("http://newcomer{}.example", i / 4));
    }
    let known = peers.known_urls();
    assert!(known.len() <= 20);
    assert!(known.contains(&resting), "a peer that answered was pushed out by strangers");
}

#[test]
fn a_full_table_of_strangers_drops_one_at_random() {
    let mut dropped = std::collections::HashSet::new();
    for _ in 0..40 {
        let lim = NetLimits { peers_known: 20, ..NetLimits::default() };
        let peers = Peers::new(lim, false, 0);
        let first: Vec<String> = (0..20).map(|i| format!("http://{}.2.2.2:8470", 20 + i)).collect();
        for (i, u) in first.iter().enumerate() {
            assert!(peers.learn(u, &format!("http://teacher{}.example", i / 4)));
        }
        assert!(peers.learn("http://90.3.3.3:8470", "http://teacher9.example"));
        let known = peers.known_urls();
        assert_eq!(known.len(), 20);
        assert!(known.contains(&"http://90.3.3.3:8470".to_string()));
        dropped.extend(first.into_iter().filter(|u| !known.contains(u)));
    }
    assert!(dropped.len() > 1, "always the same address was dropped");
}

#[test]
fn a_dropped_honest_peer_can_be_learned_again_after_a_wait() {
    let url = "http://30.1.1.1:8470";
    for (wait, again) in [(600.0, false), (0.0, true)] {
        let lim = NetLimits { peer_retry_seconds: wait, ..NetLimits::default() };
        let peers = Peers::new(lim, false, 0);
        peers.add_named("https://seed.example").unwrap();
        assert!(peers.learn(url, "http://teacher.example"));
        for _ in 0..5 {
            peers.fail(url, 0);
        }
        assert!(!peers.known_urls().contains(&url.to_string()));
        assert_eq!(peers.learn(url, "http://teacher2.example"), again);
    }
}

// ------------------------------------------------------------ a node with a peer that lies

const GENESIS: u64 = 1_800_000_000;

fn params() -> Arc<Params> {
    let tp = vec![
        "START_TARGET=904625697166532776746648320380374280103671755200316906558262375061821325311".to_string(),
        "POW_LIMIT=7237005577332262213973186563042994240829374041602535252466099000494570602495".to_string(),
    ];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

/// A peer that answers `/p2p/info` as the mode says: 0 the same chain and versions as ours,
/// 1 the same chain with another version schedule, 2 another chain. It answers nothing else.
fn fake_peer(p: &Params, mode: Arc<AtomicU8>) -> String {
    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&versions_hash(p));
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 4096];
            let k = s.read(&mut buf).unwrap_or(0);
            let (status, body) = if buf[..k].starts_with(b"GET /p2p/info") {
                let m = mode.load(Ordering::SeqCst);
                let chain = if m == 2 { "ab".repeat(32) } else { chain.clone() };
                let versions = if m == 1 { "cd".repeat(32) } else { versions.clone() };
                let zero = "00".repeat(32);
                (
                    200,
                    format!(
                        "{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"0\",\"tip\":\"{zero}\",\"work\":\"0\",\"time\":\"{GENESIS}\"}}"
                    ),
                )
            } else {
                (404, "{\"ok\":false}".to_string())
            };
            let _ = s.write_all(
                format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn start_node(name: &str, lim: NetLimits, mode: Arc<AtomicU8>) -> (Arc<Node>, PathBuf) {
    let dir = std::env::temp_dir().join(format!("goose-hostile-peers-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = params();
    let url = fake_peer(&p, mode);
    let core = Core::open(p, &dir, None, &[], U512::ZERO, Limits::default()).unwrap();
    let node = Node::new(core, lim, opts(vec![url]), Some(&dir)).unwrap();
    node.start();
    (node, dir)
}

fn opts(peers: Vec<String>) -> Options {
    Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: false,
        peers,
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: false,
        discovery: false,
        start_sync: true,
        clock_offset: 0,
    }
}

fn wait_for(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out: {what}");
}

fn fast() -> NetLimits {
    NetLimits { sync_every: 0.05, alarm_keep_seconds: 1.0, ..NetLimits::default() }
}

#[test]
fn a_version_warning_clears_when_the_peer_agrees_again() {
    let mode = Arc::new(AtomicU8::new(1));
    let (node, dir) = start_node("versions", fast(), mode.clone());
    let has = |w: &str| node.alarm_words(&node.view()).iter().any(|x| x == w);
    wait_for("the warning", || has("versions_differ"));
    mode.store(0, Ordering::SeqCst);
    wait_for("the warning to clear", || !has("versions_differ"));
    node.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_other_chain_warning_goes_and_the_peer_leaves_nothing_behind() {
    let mode = Arc::new(AtomicU8::new(2));
    let (node, dir) = start_node("chain", fast(), mode);
    let has = |w: &str| node.alarm_words(&node.view()).iter().any(|x| x == w);
    wait_for("the warning", || has("other_chain"));
    // the peer is dropped, so nothing is kept for its address any more
    wait_for("the peer's entries to go", || node.sync.as_ref().unwrap().tracked_peers() == 0);
    // and the warning does not stay for ever
    wait_for("the warning to clear", || !has("other_chain"));
    node.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn answered_peers_are_listed_for_saving_and_saved_ones_come_back_unnamed() {
    let peers = Peers::new(NetLimits::default(), false, 0);
    peers.add_named("https://seed.example").unwrap();
    peers.ok("https://seed.example", None);
    let u = "http://30.1.1.1:8470";
    assert!(peers.learn(u, "https://seed.example"));
    assert!(peers.learn("http://30.1.1.2:8470", "https://seed.example")); // never answered
    peers.ok(u, None);
    // named and never-answered addresses are not kept
    assert_eq!(peers.answered_urls(16), vec![u.to_string()]);
    let fresh = Peers::new(NetLimits::default(), false, 0);
    assert!(fresh.add_saved(u));
    assert!(!fresh.add_saved(u));
    assert!(!fresh.add_saved("not an address"));
    assert!(fresh.known_urls().contains(&u.to_string()));
}
