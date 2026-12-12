//! A fair peer list (issue 80, part 1; idea from SidGrip's PR 76): one peer under two spellings counts
//! once and is kept in one spelling, a node never keeps or hands out its own address, one IPv6 provider
//! block counts as one network, and the addresses a node gives out are shuffled and spread over networks.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::net::peers::{peer_key, Peers};
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::params::Params;

const SEED: &str = "https://seed.example";

fn table() -> Peers {
    let peers = Peers::new(NetLimits::default(), false, 0);
    peers.add_named(SEED).unwrap();
    peers
}

/// Teachers, one per address, so that the per-teacher limit never gets in the way.
fn teacher(i: usize) -> String {
    format!("http://teacher{i}.example")
}

#[test]
fn one_peer_under_two_spellings_is_one_peer() {
    let k = |u: &str| peer_key(u).unwrap();
    assert_eq!(k("http://30.1.1.1"), k("http://30.1.1.1:80"));
    assert_eq!(k("http://[::ffff:1e01:101]:8470"), k("http://30.1.1.1:8470"));
    assert_eq!(k("http://[2a01:04f8:0:0::1]:8470"), k("http://[2a01:4f8::1]:8470"));
    assert_ne!(k("http://30.1.1.1:8470"), k("https://30.1.1.1:8470"));
    assert_ne!(k("http://30.1.1.1:8470"), k("http://30.1.1.1:8471"));

    let peers = table();
    assert!(peers.learn("http://30.1.1.1:8470", &teacher(0)));
    assert!(!peers.learn("http://[::ffff:1e01:101]:8470", &teacher(1)));
    assert!(peers.learn("http://[2a01:04f8:0:0::1]:8470", &teacher(2)));
    assert!(!peers.learn("http://[2a01:4f8::1]:8470", &teacher(3)));
    assert!(!peers.add_saved("http://[2a01:4f8:0::1]:8470"));
    // kept, dialed and passed on in the one spelling
    let mut known = peers.known_urls();
    known.sort();
    assert_eq!(known, vec!["http://30.1.1.1:8470", "http://[2a01:4f8::1]:8470", SEED]);
}

#[test]
fn an_ipv4_address_written_as_ipv6_is_kept_as_ipv4() {
    let peers = table();
    assert!(peers.learn("http://[::ffff:1e01:101]:8470", &teacher(0)));
    assert!(peers.known_urls().contains(&"http://30.1.1.1:8470".to_string()));
    // the scheme's own port is left out, as older nodes write it
    assert!(peers.add_saved("https://saved.example:443"));
    assert!(peers.known_urls().contains(&"https://saved.example".to_string()));
    assert!(!peers.learn("https://saved.example", &teacher(1)));
    assert!(peers.learn("http://30.1.1.2:80", &teacher(2)));
    assert!(peers.known_urls().contains(&"http://30.1.1.2".to_string()));
}

#[test]
fn a_name_made_of_numbers_is_not_an_address() {
    use goose_node::net::wire::peer_address;
    for bad in ["http://503382273:8470", "http://0x1e.1.1.1:8470", "http://30.1.257:8470", "http://1.0x1e:8470", "http://030.1.1.1:8470"] {
        assert!(peer_address(bad).is_none(), "{bad}");
        assert!(!table().learn(bad, &teacher(0)), "{bad}");
    }
    for good in ["http://30.1.1.1:8470", "https://seed1.example", "http://0xabc.example:8470", "http://node.123abc:8470"] {
        assert!(peer_address(good).is_some(), "{good}");
    }
}

#[test]
fn a_named_address_takes_the_place_of_its_learned_twin() {
    let peers = table();
    assert!(peers.learn("http://[::ffff:1e01:101]:8470", &teacher(0)));
    peers.add_named("http://30.1.1.1:8470").unwrap();
    assert_eq!(peers.known_urls().iter().filter(|u| u.contains("30.1.1.1")).count(), 1);
    peers.add_named("http://[::ffff:1e01:101]:8470").unwrap(); // two named spellings are the operator's call
    assert_eq!(peers.known_urls().len(), 3);
}

#[test]
fn a_dropped_peer_is_not_learned_back_under_another_spelling() {
    let lim = NetLimits::default();
    let peers = Peers::new(lim.clone(), false, 0);
    peers.add_named(SEED).unwrap();
    let u = "http://30.1.1.1:8470";
    assert!(peers.learn(u, &teacher(0)));
    for _ in 0..lim.peer_fails {
        peers.fail(u, 0);
    }
    assert!(!peers.known_urls().contains(&u.to_string()));
    assert!(!peers.learn("http://[::ffff:1e01:101]:8470", &teacher(1)));
    assert!(!peers.learn(u, &teacher(2)));
}

#[test]
fn an_address_found_to_be_this_node_is_dropped_and_never_learned_again() {
    let peers = table();
    let u = "http://30.1.1.1:8470";
    assert!(peers.learn(u, &teacher(0)));
    peers.ok(u, Some("30.1.1.1"));
    assert!(peers.addresses_for_answer().contains(&u.to_string()));
    peers.mark_self(u);
    assert!(!peers.known_urls().contains(&u.to_string()));
    assert!(!peers.active_urls().contains(&u.to_string()));
    assert!(!peers.addresses_for_answer().contains(&u.to_string()));
    assert!(peers.is_self("http://[::ffff:1e01:101]:8470"));
    assert!(!peers.learn(u, &teacher(1)));
    assert!(!peers.learn("http://[::ffff:1e01:101]:8470", &teacher(2)));
    assert!(!peers.add_saved(u));
    // a named address (a seed name may stand for several nodes) rests instead of going for good
    peers.mark_self(SEED);
    assert!(peers.known_urls().contains(&SEED.to_string()));
    assert!(!peers.active_urls().contains(&SEED.to_string()));
    assert!(!peers.is_self(SEED));
}

#[test]
fn the_list_of_own_addresses_stays_small() {
    let lim = NetLimits { peers_known: 1024, peers_per_source: 1024, ..NetLimits::default() };
    let peers = Peers::new(lim, false, 0);
    let urls: Vec<String> = (0..100).map(|i| format!("http://31.{i}.0.1:8470")).collect();
    for u in &urls {
        assert!(peers.learn(u, &teacher(0)));
        peers.mark_self(u);
    }
    assert!(peers.known_urls().is_empty());
    assert!(!peers.is_self(&urls[0]));
    assert!(peers.is_self(&urls[99]));
    assert_eq!(urls.iter().filter(|u| peers.is_self(u)).count(), 64);
}

#[test]
fn only_this_node_can_read_its_nonce_and_no_two_are_alike() {
    let a = Peers::new(NetLimits::default(), false, 0);
    let b = Peers::new(NetLimits::default(), false, 0);
    let (n1, n2) = (a.nonce().unwrap(), a.nonce().unwrap());
    assert_eq!(n1.len(), 32);
    assert!(n1.bytes().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(n1, n2, "two answers must not be linked");
    assert!(a.own_nonce(&n1) && a.own_nonce(&n2));
    assert!(!b.own_nonce(&n1), "another node must not take it for its own");
    // a tampered, short, long or odd one is nobody's
    let mut t = n1.clone().into_bytes();
    t[31] = if t[31] == b'0' { b'1' } else { b'0' };
    assert!(!a.own_nonce(std::str::from_utf8(&t).unwrap()));
    for x in ["", "zz", &n1[..30], &format!("{n1}00"), &"g".repeat(32)] {
        assert!(!a.own_nonce(x), "{x}");
    }
}

#[test]
fn one_ipv6_provider_block_counts_as_one_network_when_slots_are_filled() {
    let lim = NetLimits::default();
    let peers = table();
    // the free slots are taken first, so the candidates below wait their turn
    let fillers: Vec<String> = (0..lim.peers_out - 1).map(|i| format!("http://{}.9.0.1:8470", 60 + i)).collect();
    for (i, u) in fillers.iter().enumerate() {
        assert!(peers.learn(u, &teacher(500 + i)));
    }
    // many /64s and /48s of one /32, learned before the honest ones: under narrower groups each would
    // look like a network of its own and, being older, they would take every slot that opens
    for i in 0..20 {
        assert!(peers.learn(&format!("http://[2a01:4f8:{:x}:{:x}::1]:8470", 1 + i / 2, i + 1), &teacher(i)));
    }
    for i in 0..20 {
        assert!(peers.learn(&format!("http://[2a02:{:x}:5::1]:8470", 0x100 + i), &teacher(100 + i)));
    }
    for u in &fillers {
        for _ in 0..lim.peer_fails {
            peers.fail(u, 0);
        }
    }
    let active = peers.active_urls();
    let one_block = active.iter().filter(|u| u.contains("[2a01:4f8:")).count();
    assert_eq!(active.len(), lim.peers_out, "{active:?}");
    assert!(one_block <= 1, "one /48 holds {one_block} of {active:?}");
}

/// Learns and answers `urls` (literal IPv4 addresses), each from its own teacher.
fn answered(peers: &Peers, urls: &[String]) {
    for (i, u) in urls.iter().enumerate() {
        assert!(peers.learn(u, &teacher(1000 + i)), "{u}");
        let ip = u.trim_start_matches("http://").split(':').next().unwrap();
        peers.ok(u, Some(ip));
    }
}

#[test]
fn peer_answers_hold_at_most_two_of_one_network_while_others_wait() {
    let lim = NetLimits { peers_known: 1024, peers_per_source: 64, peers_answer_max: 12, ..NetLimits::default() };
    let peers = Peers::new(lim, false, 0);
    let crowd: Vec<String> = (0..20).map(|i| format!("http://30.1.{i}.1:8470")).collect();
    let spread: Vec<String> = (0..10).map(|i| format!("http://{}.2.0.1:8470", 40 + i)).collect();
    answered(&peers, &crowd);
    answered(&peers, &spread);
    for _ in 0..20 {
        let a = peers.addresses_for_answer();
        assert_eq!(a.iter().filter(|u| u.contains("//30.1.")).count(), 2, "{a:?}");
        for u in &spread {
            assert!(a.contains(u), "{u} missing from {a:?}");
        }
        assert_eq!(a.len(), 12);
    }
}

#[test]
fn peer_answers_do_not_shrink_on_a_network_of_few_providers() {
    let lim = NetLimits { peers_known: 1024, peers_per_source: 64, ..NetLimits::default() };
    let max = lim.peers_answer_max;
    let peers = Peers::new(lim, false, 0);
    let crowd: Vec<String> = (0..40).map(|i| format!("http://30.1.{i}.1:8470")).collect();
    let spread: Vec<String> = (0..3).map(|i| format!("http://{}.2.0.1:8470", 40 + i)).collect();
    answered(&peers, &crowd);
    answered(&peers, &spread);
    let a = peers.addresses_for_answer();
    assert_eq!(a.len(), max);
    for u in &spread {
        assert!(a.contains(u), "the few other networks always come first: {u} missing");
    }
}

#[test]
fn peer_answers_are_shuffled_so_every_node_gets_its_turn() {
    let lim = NetLimits { peers_known: 1024, peers_per_source: 64, ..NetLimits::default() };
    let max = lim.peers_answer_max;
    let peers = Peers::new(lim, false, 0);
    // more public nodes, each in a network of its own, than one answer holds
    let urls: Vec<String> = (0..max + 16).map(|i| format!("http://{}.{}.0.1:8470", 40 + i / 200, i % 200)).collect();
    answered(&peers, &urls);
    let mut seen = HashSet::new();
    let mut firsts = HashSet::new();
    for _ in 0..40 {
        let a = peers.addresses_for_answer();
        assert_eq!(a.len(), max);
        firsts.insert(a[0].clone());
        seen.extend(a);
    }
    // before, the same oldest 32 were always given and the newer ones never
    assert_eq!(seen.len(), urls.len(), "never handed out: {:?}", urls.iter().filter(|u| !seen.contains(*u)).collect::<Vec<_>>());
    assert!(firsts.len() > 1, "the order never changed");
}

// ------------------------------------------------------------ a node that reaches itself

const GENESIS: u64 = 1_800_000_000;

fn params() -> Arc<Params> {
    let tp = vec![
        "START_TARGET=904625697166532776746648320380374280103671755200316906558262375061821325311".to_string(),
        "POW_LIMIT=7237005577332262213973186563042994240829374041602535252466099000494570602495".to_string(),
    ];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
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

#[test]
fn a_public_node_that_dials_itself_drops_that_address() {
    let dir: PathBuf = std::env::temp_dir().join(format!("goose-peer-list-{}-self", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::open(params(), &dir, None, &[], U512::ZERO, Limits::default()).unwrap();
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: true,
        peers: vec![],
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: false,
        discovery: false,
        start_sync: true,
        clock_offset: 0,
    };
    let lim = NetLimits { sync_every: 0.05, ..NetLimits::default() };
    let node = Node::new(core, lim, opts, Some(&dir)).unwrap();
    node.start();
    // its own address, as another node's answer might give it
    let me = format!("http://127.0.0.1:{}", node.port());
    assert!(node.peers.learn(&me, "http://teacher.example"));
    wait_for("the node to drop its own address", || node.peers.is_self(&me));
    assert!(!node.peers.known_urls().contains(&me));
    assert!(!node.peers.learn(&me, "http://teacher2.example"));
    assert!(!node.peers.learn(&format!("http://[::ffff:7f00:1]:{}", node.port()), "http://teacher3.example"));
    // the same address given by the operator (a seed name may stand for this node too): it rests
    let named = format!("http://127.0.0.1:{}", node.port());
    node.peers.add_named(&named).unwrap();
    wait_for("the named address to rest", || {
        node.peers.with(&named, |p| p.retry_at > node.peers.mono() + 60.0).unwrap_or(false)
    });
    assert!(!node.peers.active_urls().contains(&named));
    let info = goose_node::net::routes::info_obj(&node);
    assert!(node.peers.own_nonce(info["nonce"].as_str().unwrap()));
    assert!(node.peers.known_urls().contains(&named), "a named address is never dropped for it");
    node.stop();
    let _ = std::fs::remove_dir_all(dir);
}
