//! A public node asks to be listed (issue 96, public community nodes part 2; idea and first code from SidGrip's
//! PR 76). One test for each attack in the deep review of that PR: a stranger cannot ban someone else's node
//! (H1) or push real bans out (M2), a copied `/p2p/info` answer is not listed (H2), one provider cannot fill
//! the list (H3), the address need not be the caller's (H4), and a name a stranger gives is looked up within a
//! time limit, never past an outbound proxy (M1, M3).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::client::{fetch, within};
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::net::peers::{net_of, Peers, ANNOUNCED_MAX, ANNOUNCED_OUT, ANNOUNCED_PER_NET, RECHECK_SECONDS};
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::params::Params;
use goose_rules::pow;
use serde_json::json;

fn table() -> Peers {
    Peers::new(NetLimits { peers_known: 4096, ..NetLimits::default() }, false, 0)
}

/// Asked to be listed by a caller of its own network, then checked and failed.
fn announce_and_fail(peers: &Peers, url: &str, caller: &str) -> &'static str {
    let r = peers.announce(url, caller, true);
    if r == "accepted" {
        let u = peers.take_check().expect("due for a check");
        peers.check_failed(&u);
    }
    r
}

#[test]
fn a_failed_check_never_bans_the_address_or_pushes_real_bans_out() {
    let peers = table();
    // a real ban: a peer on another chain
    let banned = "http://50.1.1.1:8470";
    assert!(peers.learn(banned, "http://teacher.example"));
    peers.mark_other_chain(banned);
    assert!(!peers.learn(banned, "http://teacher2.example"));
    // H1: a stranger names someone else's node, which is down at the moment of the check
    let victim = "http://30.1.1.1:8470";
    assert_eq!(announce_and_fail(&peers, victim, &net_of("66.6.6.6")), "accepted");
    assert!(!peers.known_urls().contains(&victim.to_string()));
    // the victim's own request and the gossip about it are taken at once
    assert_eq!(peers.announce(victim, &net_of("30.1.1.1"), true), "accepted");
    let other = table();
    assert_eq!(announce_and_fail(&other, victim, "66.6"), "accepted");
    assert!(other.learn(victim, "http://teacher.example"), "a failed check left a ban");
    // M2: thousands of dead addresses, each from a network of its own, do not flush the real ban
    for i in 0..3000u32 {
        let url = format!("http://{}.{}.{}.1:8470", 40 + i / 65536, (i / 256) % 256, i % 256);
        announce_and_fail(&other, &url, &format!("caller-{i}"));
    }
    other.learn(banned, "http://teacher.example");
    other.mark_other_chain(banned);
    for i in 0..3000u32 {
        announce_and_fail(&other, &format!("http://{}.9.{}.1:8470", 100 + i / 256, i % 256), &format!("c-{i}"));
    }
    assert!(!other.learn(banned, "http://teacher3.example"), "the ban was pushed out");
    assert_eq!(other.announce(banned, "c", true), "refused");
}

#[test]
fn a_waiting_address_is_neither_asked_nor_handed_out_until_it_passes() {
    let peers = table();
    let u = "http://30.1.1.1:8470";
    assert_eq!(peers.announce(u, "40.1", true), "accepted");
    assert!(peers.take_due(peers.mono() + 1.0).is_empty(), "a waiting address was asked");
    // even if something marked it as answering (a copied /p2p/info), it is not handed out
    peers.ok(u, Some("30.1.1.1"));
    assert!(peers.addresses_for_answer().is_empty());
    assert_eq!(peers.take_check().as_deref(), Some(u));
    assert!(peers.take_check().is_none(), "checked twice at once");
    assert!(peers.vouch(u));
    assert_eq!(peers.addresses_for_answer(), vec![u.to_string()]);
    assert!(peers.active_urls().contains(&u.to_string()));
}

#[test]
fn asking_again_tells_the_node_whether_its_check_is_still_to_come_or_it_is_listed() {
    // issue 108: "known" told a node nothing; it now hears "waiting" until it passed, then "listed"
    let peers = table();
    let u = "http://30.1.1.1:8470";
    assert_eq!(peers.announce(u, "40.1", true), "accepted");
    assert_eq!(peers.announce(u, "40.1", true), "waiting");
    let c = peers.take_check().unwrap();
    assert_eq!(peers.announce(u, "40.1", true), "waiting", "while it is being checked");
    peers.ok(&c, Some("30.1.1.1"));
    assert!(peers.vouch(&c));
    assert_eq!(peers.announce(u, "40.1", true), "listed");
    // a peer this node found itself, never reached: known, not handed out
    assert!(peers.learn("http://31.1.1.1:8470", "http://teacher.example"));
    assert_eq!(peers.announce("http://31.1.1.1:8470", "40.2", true), "known");
    // a failed check forgets it: asking again starts over
    let v = "http://32.1.1.1:8470";
    assert_eq!(announce_and_fail(&peers, v, "40.3"), "accepted");
    assert_eq!(peers.announce(v, "40.3", true), "accepted");
}

#[test]
fn one_provider_cannot_fill_the_list_and_listed_peers_take_few_slots() {
    let peers = table();
    let v6: Vec<_> = (0..40).map(|i| peers.announce(&format!("http://[2a01:4f8:{i:x}::1]:8470"), &format!("c6-{i}"), true)).collect();
    assert_eq!(v6.iter().filter(|r| **r == "accepted").count(), ANNOUNCED_PER_NET, "one IPv6 /32");
    let v4: Vec<_> = (0..40).map(|i| peers.announce(&format!("http://30.1.{i}.1:8470"), &format!("c4-{i}"), true)).collect();
    assert_eq!(v4.iter().filter(|r| **r == "accepted").count(), ANNOUNCED_PER_NET, "one IPv4 /16");
    // one waiting address for each calling network
    assert_eq!(peers.announce("http://31.1.1.1:8470", "same", true), "accepted");
    assert_eq!(peers.announce("http://32.1.1.1:8470", "same", true), "full");
    for i in 0..40 {
        peers.announce(&format!("http://{}.1.1.1:8470", 40 + i), &format!("w-{i}"), true);
    }
    let listed: Vec<String> = peers.known_urls();
    assert_eq!(listed.len(), ANNOUNCED_MAX, "{listed:?}");
    while let Some(u) = peers.take_check() {
        peers.ok(&u, Some(u.trim_start_matches("http://").trim_start_matches('[').split([']', ':']).next().unwrap()));
        peers.vouch(&u);
    }
    assert!(peers.active_urls().len() <= ANNOUNCED_OUT, "{:?}", peers.active_urls());
    assert!(peers.addresses_for_answer().len() > ANNOUNCED_OUT, "listed peers are handed out even when not asked");
}

#[test]
fn the_address_need_not_be_the_callers_and_strangers_get_no_private_or_odd_ones() {
    assert_eq!(net_of("70.2.3.4"), "70.2");
    assert_eq!(net_of("2a01:4f8:1:2::3"), "2a01:4f8");
    assert_eq!(net_of("::ffff:70.2.3.4"), "70.2");
    let peers = table();
    // H4: behind a hosting proxy, NAT or on two IP versions a node calls from another address
    assert_eq!(peers.announce("http://60.1.1.1:8470", &net_of("70.2.3.4"), true), "accepted");
    assert_eq!(peers.announce("https://node.example", &net_of("2a01:4f8::9"), true), "accepted");
    assert_eq!(peers.announce("http://60.1.1.1:8470", "x", true), "waiting");
    for bad in ["http://10.0.0.1:8470", "http://127.0.0.1:8470", "http://[::1]:8470", "http://61.1.1.1:22", "ftp://x", "http://0x1e.1.1.1:8470"] {
        assert_eq!(peers.announce(bad, "y", true), "refused", "{bad}");
    }
    // M3: through an outbound proxy a name would be looked up here, past the proxy
    assert_eq!(peers.announce("https://named.example", "z1", false), "refused");
    assert_eq!(peers.announce("http://62.1.1.1:8470", "z2", false), "accepted");
    assert_eq!(peers.announce("http://abcdefgh234567.onion:8470", "z3", false), "accepted");
}

#[test]
fn listed_peers_are_checked_again_first_and_a_dead_one_leaves_without_a_ban() {
    let peers = table();
    let a = "http://30.1.1.1:8470";
    peers.announce(a, "c1", true);
    assert_eq!(peers.take_check().as_deref(), Some(a));
    assert!(peers.vouch(a));
    peers.with(a, |p| p.checked_at -= RECHECK_SECONDS + 1.0);
    // a steady stream of newcomers cannot keep the listed one from its check
    peers.announce("http://31.1.1.1:8470", "c2", true);
    assert_eq!(peers.take_check().as_deref(), Some(a));
    peers.check_failed(a);
    assert!(peers.known_urls().contains(&a.to_string()), "one strike is not enough");
    peers.with(a, |p| p.checked_at -= RECHECK_SECONDS);
    assert_eq!(peers.take_check().as_deref(), Some(a));
    peers.check_failed(a);
    assert!(!peers.known_urls().contains(&a.to_string()));
    assert!(peers.learn(a, "http://teacher.example"), "a dead listed peer left a ban");
}

#[test]
fn one_caller_or_one_machine_holds_few_listed_slots() {
    let peers = table();
    for (i, u) in ["http://30.1.1.1:8470", "http://40.1.1.1:8470"].iter().enumerate() {
        assert_eq!(peers.announce(u, "c", true), "accepted", "{i}");
        let u = peers.take_check().unwrap();
        assert!(peers.vouch(&u));
    }
    assert_eq!(peers.announce("http://50.1.1.1:8470", "c", true), "full", "one network holds two at most");
    // two names for a machine already listed: the second takes no slot of its network
    let (x, y) = ("https://a.example", "https://b.example");
    assert_eq!(peers.announce(x, "d1", true), "accepted");
    assert_eq!(peers.announce(y, "d2", true), "accepted");
    // as the check would find them, one after the other
    assert_eq!(peers.take_check().as_deref(), Some(x));
    peers.with(x, |p| p.ip = Some("60.1.1.1".into()));
    assert!(peers.vouch(x));
    assert_eq!(peers.take_check().as_deref(), Some(y));
    peers.with(y, |p| p.ip = Some("60.1.1.1".into()));
    assert!(!peers.vouch(y));
    assert!(!peers.known_urls().contains(&y.to_string()));
}

#[test]
fn a_busy_address_goes_to_the_back_and_cannot_hold_up_the_others() {
    let peers = table();
    let (a, b) = ("http://30.1.1.1:8470", "http://31.1.1.1:8470");
    peers.announce(a, "c1", true);
    peers.announce(b, "c2", true);
    assert_eq!(peers.take_check().as_deref(), Some(a));
    peers.check_later(a); // it answered 503
    assert_eq!(peers.take_check().as_deref(), Some(b), "one busy address froze the queue");
    peers.check_later(b);
    // they take turns
    for want in [a, b, a, b] {
        assert_eq!(peers.take_check().as_deref(), Some(want));
        peers.check_later(want);
    }
    assert!(peers.known_urls().is_empty(), "three busy answers count as a failed check");
    assert!(peers.learn(a, "http://teacher.example"), "and leave no ban");
}

#[test]
fn a_nodes_own_address_takes_the_place_of_names_strangers_listed_for_it() {
    let peers = table();
    let own = "http://60.1.1.1:8470";
    // two names for the victim's machine, which would fill its network
    for (i, alias) in ["http://victim-alias.example:8470", "http://victim-alias2.example:8470"].iter().enumerate() {
        peers.announce(alias, &format!("stranger-{i}"), true);
        assert_eq!(peers.take_check().as_deref(), Some(*alias));
        peers.with(alias, |p| p.ip = Some("60.1.1.1".into()));
        // (the first name of a machine is listed; the second is a twin of it)
        assert_eq!(peers.vouch(alias), i == 0);
    }
    peers.announce("http://victim-alias3.example:8470", "stranger-3", true);
    peers.take_check();
    peers.with("http://victim-alias3.example:8470", |p| p.ip = Some("60.1.2.2".into()));
    assert!(peers.vouch("http://victim-alias3.example:8470"), "another machine of that network");
    assert_eq!(peers.announce(own, "60.1", true), "accepted", "the names filled the victim's network");
    assert_eq!(peers.take_check().as_deref(), Some(own));
    peers.with(own, |p| p.ip = Some("60.1.1.1".into()));
    assert!(peers.vouch(own));
    let listed = peers.addresses_for_answer();
    assert!(listed.contains(&own.to_string()) && !listed.iter().any(|u| u.contains("victim-alias.")), "{listed:?}");
}

#[test]
fn a_slow_name_lookup_ends_in_its_time_and_few_run_at_once() {
    let t = Instant::now();
    assert_eq!(within(Duration::from_millis(200), || std::thread::sleep(Duration::from_secs(3))), None);
    assert!(t.elapsed() < Duration::from_secs(2));
    assert_eq!(within(Duration::from_secs(5), || 7), Some(7));
    let slow: Vec<_> = (0..8)
        .map(|_| std::thread::spawn(|| within(Duration::from_millis(300), || std::thread::sleep(Duration::from_secs(4)))))
        .collect();
    std::thread::sleep(Duration::from_millis(100));
    let t = Instant::now();
    assert_eq!(within(Duration::from_secs(5), || 7), None, "past the cap a lookup is refused at once");
    assert!(t.elapsed() < Duration::from_secs(1));
    for h in slow {
        let _ = h.join();
    }
}

// ------------------------------------------------------------ live nodes

const GENESIS: u64 = 1_800_000_000;

fn params() -> Arc<Params> {
    let tp = vec![
        "START_TARGET=904625697166532776746648320380374280103671755200316906558262375061821325311".to_string(),
        "POW_LIMIT=7237005577332262213973186563042994240829374041602535252466099000494570602495".to_string(),
    ];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

/// Mines one block on the tip at clock `now` (as tests/in_step.rs) and returns it.
fn mine(core: &mut Core, now: u64) -> Vec<u8> {
    let p = core.params.clone();
    let t = core.template([7u8; 32], &[], now, 0).unwrap();
    let mut hdr = t.header.unwrap();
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
    hdr.extend_from_slice(&t.body.unwrap());
    assert_eq!(core.offer_block(&None, &hdr, now).unwrap().status, "accepted");
    hdr
}

/// Blocks this many deep, so that a copy stating height 0 is far behind (sync.rs CHECK_LAG is 100).
const BLOCKS: u64 = 120;

fn core(tag: &str, blocks: &[Vec<u8>]) -> (Core, PathBuf) {
    let dir = std::env::temp_dir().join(format!("goose-announce-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut core = Core::open(params(), &dir, None, &[], U512::ZERO, Limits::default()).unwrap();
    for (i, b) in blocks.iter().enumerate() {
        assert_eq!(core.offer_block(&None, b, GENESIS + 30 * (i as u64 + 1)).unwrap().status, "accepted");
    }
    (core, dir)
}

fn node(tag: &str, peers: Vec<String>, discovery: bool) -> (Arc<Node>, PathBuf) {
    node_on(tag, peers, discovery, &[])
}

fn node_on(tag: &str, peers: Vec<String>, discovery: bool, blocks: &[Vec<u8>]) -> (Arc<Node>, PathBuf) {
    node_as(tag, peers, discovery, true, blocks)
}

/// `public`: false for a node as a wallet runs it (on this PC only, asks peers, learns from them).
fn node_as(tag: &str, peers: Vec<String>, discovery: bool, public: bool, blocks: &[Vec<u8>]) -> (Arc<Node>, PathBuf) {
    node_with(tag, peers, discovery, public, blocks, NetLimits::default())
}

fn node_with(
    tag: &str,
    peers: Vec<String>,
    discovery: bool,
    public: bool,
    blocks: &[Vec<u8>],
    lim: NetLimits,
) -> (Arc<Node>, PathBuf) {
    let (core, dir) = core(tag, blocks);
    let real = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public,
        peers,
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: false,
        discovery,
        start_sync: true,
        clock_offset: (GENESIS + 30 * (blocks.len() as u64 + 1)) as i64 - real as i64,
    };
    let lim = NetLimits { sync_every: 0.05, announce_soon: 1.0, ..lim };
    let n = Node::new(core, lim, opts, Some(&dir)).unwrap();
    (n, dir)
}

fn wait_for(what: &str, f: impl Fn() -> bool) {
    wait_secs(30, what, f)
}

fn wait_secs(secs: u64, what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out: {what}");
}

/// A relay that copies a real node's `/p2p/info` and has nothing else; with `first`, it states height 0 and
/// serves the first header (which anyone has) for every header asked.
fn copier(real: Arc<Node>, first: Option<String>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).to_string();
            let (code, body) = if head.starts_with("GET /p2p/info ") {
                let mut info = goose_node::net::routes::info_obj(&real);
                if first.is_some() {
                    info["height"] = json!("0");
                }
                (200, info.to_string())
            } else if let (true, Some(h)) = (head.starts_with("GET /p2p/headers?"), &first) {
                (200, json!({"ok": true, "headers": [h]}).to_string())
            } else {
                (404, json!({"ok": false, "error": "not_found"}).to_string())
            };
            let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    format!("http://127.0.0.1:{port}")
}

#[test]
fn a_seed_lists_a_real_node_that_asks_and_not_a_copy_of_its_info() {
    let (mut c, d0) = core("miner", &[]);
    let blocks: Vec<Vec<u8>> = (1..=BLOCKS).map(|i| mine(&mut c, GENESIS + 30 * i)).collect();
    let first = goose_node::hex(&c.headers_from(0, 1).unwrap()[0]);
    drop(c);
    let (seed, d1) = node_on("seed", vec![], true, &blocks);
    seed.start();
    let seed_url = format!("http://127.0.0.1:{}", seed.port());
    let (real, d2) = node_on("real", vec![seed_url.clone()], true, &blocks);
    let real_url = format!("http://127.0.0.1:{}", real.port());
    // H2: copies ask first (by hand, as a stranger would); each is checked and forgotten, never handed out.
    // One has nothing but the info; one states height 0 and serves the first header for anything.
    let lim = NetLimits::default();
    for fake in [copier(real.clone(), None), copier(real.clone(), Some(first.clone()))] {
        let (code, out, _) = fetch("http", "127.0.0.1", seed.port(), "POST", "/p2p/peers", Some(&json!({"url": fake})), 4096, false, &lim).unwrap();
        assert_eq!((code, out["status"].as_str()), (200, Some("accepted")));
        wait_for("the copy to be checked", || !seed.peers.known_urls().contains(&fake));
        assert!(seed.peers.addresses_for_answer().is_empty(), "{fake} was listed");
    }
    // the real node asks by itself (`--advertise`) once it has reached the seed, and passes
    real.advertise.set(real_url.clone()).unwrap();
    real.start();
    wait_for("the real node to be listed", || seed.peers.addresses_for_answer().contains(&real_url));
    assert!(seed.peers.with(&real_url, |p| p.vouched).unwrap());
    real.stop();
    seed.stop();
    let _ = (std::fs::remove_dir_all(d0), std::fs::remove_dir_all(d1), std::fs::remove_dir_all(d2));
}

#[test]
fn an_https_address_that_answers_byte_by_byte_does_not_keep_the_listing_thread() {
    // it takes every connection and begins a TLS record, then sends one byte of it at a time
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let slow = format!("https://127.0.0.1:{}", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            std::thread::spawn(move || {
                let _ = s.read(&mut [0u8; 4096]);
                let _ = s.write_all(&[22, 3, 3, 0x40, 0]);
                while s.write_all(&[2]).is_ok() {
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
        }
    });
    let lim = NetLimits { client_total_seconds: 2.0, ..NetLimits::default() };
    let (seed, dir) = node_with("slow", vec![], true, true, &[], lim);
    seed.start();
    assert_eq!(seed.peers.announce(&slow, "stranger", true), "accepted");
    wait_secs(20, "the check of the slow address to end", || !seed.peers.known_urls().contains(&slow));
    assert!(seed.peers.addresses_for_answer().is_empty());
    seed.stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn three_seeds_hand_out_two_checked_community_nodes_and_a_wallet_dials_them() {
    // issue 108 (F5 "done when"): a test net with 3 seeds and 2 community nodes; a wallet that knows only the seeds
    // ends up asking the community nodes, and each community node can see that the seeds list it
    let (mut c, d0) = core("net-miner", &[]);
    let blocks: Vec<Vec<u8>> = (1..=BLOCKS).map(|i| mine(&mut c, GENESIS + 30 * i)).collect();
    drop(c);
    let url = |n: &Arc<Node>| format!("http://127.0.0.1:{}", n.port());
    let mut dirs = vec![d0];
    let mut seeds: Vec<Arc<Node>> = Vec::new();
    for i in 0..3 {
        // as on the live net, each seed names the seeds before it
        let (s, d) = node_on(&format!("net-seed{i}"), seeds.iter().map(url).collect(), true, &blocks);
        s.start();
        seeds.push(s);
        dirs.push(d);
    }
    let seed_urls: Vec<String> = seeds.iter().map(url).collect();
    let mut community: Vec<Arc<Node>> = Vec::new();
    for i in 0..2 {
        // one after the other: on 127.0.0.1 both call from one network, which may have one address waiting
        let (m, d) = node_on(&format!("net-community{i}"), seed_urls.clone(), true, &blocks);
        let me = url(&m);
        m.advertise.set(me.clone()).unwrap();
        m.start();
        wait_secs(90, "every seed to list the community node", || {
            seeds.iter().all(|s| s.peers.addresses_for_answer().contains(&me))
        });
        // the node hears it: each seed answers "listed" when it asks again, and the local status counts them
        let lim = NetLimits::default();
        for s in &seeds {
            let (code, out, _) = fetch("http", "127.0.0.1", s.port(), "POST", "/p2p/peers", Some(&json!({"url": me})), 4096, false, &lim).unwrap();
            assert_eq!((code, out["status"].as_str()), (200, Some("listed")));
        }
        // and the node's own listing loop hears it (its first answers came before the check: it asks again soon)
        wait_secs(90, "the community node to hear that every seed lists it", || {
            let st = m.listing_status(&me);
            (st["asked"].as_u64(), st["listed"].as_u64()) == (Some(3), Some(3))
        });
        community.push(m);
        dirs.push(d);
    }
    let want: Vec<String> = community.iter().map(url).collect();
    let (wallet, d) = node_as("net-wallet", seed_urls.clone(), true, false, &blocks);
    dirs.push(d);
    wallet.start();
    wait_secs(90, "the wallet to ask and reach both community nodes", || {
        let active = wallet.peers.active_urls();
        want.iter().all(|u| active.contains(u) && wallet.peers.with(u, |p| p.last_ok.is_some()).unwrap_or(false))
    });
    wallet.stop();
    for n in community.iter().chain(seeds.iter()) {
        n.stop();
    }
    for d in dirs {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn a_node_that_learns_no_peers_has_no_listing_call() {
    let (n, d) = node("nodisc", vec![], false);
    n.start();
    let lim = NetLimits::default();
    let (code, _, _) = fetch("http", "127.0.0.1", n.port(), "POST", "/p2p/peers", Some(&json!({"url": "http://60.1.1.1:8470"})), 4096, false, &lim).unwrap();
    assert_eq!(code, 404);
    n.stop();
    let _ = std::fs::remove_dir_all(d);
}

// ------------------------------------------------------------ a listed node announces again

/// A table whose peers_out slots are all taken, so a peer learned later is known but not asked.
fn full_of_active() -> Peers {
    let peers = table();
    for i in 1..=8u8 {
        assert!(peers.learn(&format!("http://30.0.{i}.1:8470"), "http://seed0.example:8470"));
    }
    assert_eq!(peers.active_urls().len(), 8);
    peers
}

#[test]
fn a_peer_learned_from_gossip_and_never_asked_can_still_ask_to_be_listed() {
    let peers = full_of_active();
    let community = "http://44.1.2.3:8470";
    assert!(peers.learn(community, "http://30.0.1.1:8470"));
    assert!(!peers.active_urls().contains(&community.to_string()));
    assert_eq!(peers.announce(community, "44.1", true), "accepted");
    assert_eq!(peers.announce(community, "44.1", true), "waiting");
    let c = peers.take_check().expect("the address waits for its check");
    assert_eq!(c, community);
    peers.ok(&c, Some("44.1.2.3"));
    assert!(peers.vouch(&c));
    assert_eq!(peers.announce(community, "44.1", true), "listed");
    assert!(peers.addresses_for_answer().contains(&community.to_string()));
    // points from before do not keep one out: its own check decides, as for a new address
    let bad = "http://45.1.2.3:8470";
    assert!(peers.learn(bad, "http://30.0.1.1:8470"));
    peers.with(bad, |p| p.points = 60);
    assert_eq!(peers.announce(bad, "45.1", true), "accepted");
    assert_eq!(peers.take_check().as_deref(), Some(bad));
}

#[test]
fn a_peer_reached_before_but_not_for_a_day_can_ask_to_be_listed_again() {
    let peers = full_of_active();
    let url = "http://44.1.2.3:8470";
    assert!(peers.learn(url, "http://30.0.1.1:8470"));
    peers.ok(url, Some("44.1.2.3"));
    assert!(!peers.active_urls().contains(&url.to_string()));
    assert_eq!(peers.announce(url, "44.1", true), "listed", "reached today: handed out");
    // not reached for 25 hours: no longer handed out, so its own request must put it in the queue
    let now = peers.mono();
    peers.with(url, |p| p.last_ok = Some(now - 25.0 * 3600.0));
    assert_eq!(peers.announce(url, "44.1", true), "accepted");
    assert_eq!(peers.announce(url, "44.1", true), "waiting");
    let c = peers.take_check().expect("the address waits for its check");
    assert_eq!(c, url);
    peers.ok(&c, Some("44.1.2.3"));
    assert!(peers.vouch(&c));
    assert_eq!(peers.announce(url, "44.1", true), "listed");
}

#[test]
fn a_peer_that_rested_after_an_outage_can_ask_to_be_listed_again_with_a_clean_slate() {
    let peers = full_of_active();
    let url = "http://44.1.2.3:8470";
    assert!(peers.learn(url, "http://30.0.1.1:8470"));
    peers.ok(url, Some("44.1.2.3"));
    let outage = || {
        for _ in 0..5 {
            peers.fail(url, 10);
        }
    };
    outage();
    assert_eq!(peers.with(url, |p| p.points), Some(50), "it rests and stays known, with its points");
    let now = peers.mono();
    peers.with(url, |p| p.last_ok = Some(now - 25.0 * 3600.0));
    assert_eq!(peers.announce(url, "44.1", true), "accepted");
    assert_eq!(peers.take_check().as_deref(), Some(url));
    peers.ok(url, Some("44.1.2.3"));
    assert!(peers.vouch(url));
    // the old points are gone: a second outage is a rest again, not a drop at 100 points
    outage();
    assert!(peers.known_urls().contains(&url.to_string()), "dropped for points from before its check");
    assert_eq!(peers.announce(url, "44.1", true), "listed");
}

#[test]
fn a_known_address_asking_is_held_to_the_limit_of_one_waiting_address_for_each_caller() {
    let peers = full_of_active();
    let (a, b) = ("http://44.1.2.3:8470", "http://46.1.2.3:8470");
    assert!(peers.learn(a, "http://30.0.1.1:8470") && peers.learn(b, "http://30.0.1.1:8470"));
    assert_eq!(peers.announce(a, "44.1", true), "accepted");
    assert_eq!(peers.announce(b, "44.1", true), "full", "a second waiting address from one caller");
    assert_eq!(peers.take_check().as_deref(), Some(a));
    assert!(peers.take_check().is_none(), "the refused address was put in the queue");
}

/// A seed that answers `GET /p2p/info` like a node of the test chain and `POST /p2p/peers` with `status`.
fn seed_answering(tag: &str, status: u16) -> (String, PathBuf) {
    let (src, dir) = node(&format!("{tag}-src"), vec![], false);
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).to_string();
            let (code, body) = if head.starts_with("GET /p2p/info ") {
                (200, goose_node::net::routes::info_obj(&src).to_string())
            } else if head.starts_with("POST /p2p/peers ") {
                (status, json!({"error": "test"}).to_string())
            } else {
                (200, json!({"peers": [], "txs": [], "snapshot": null}).to_string())
            };
            let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (url, dir)
}

/// What a public node hears from a seed whose answer to its request to be listed has this HTTP status.
fn heard_with(tag: &str, status: u16) -> String {
    let (seed, d0) = seed_answering(tag, status);
    let (n, d1) = node_on(tag, vec![seed.clone()], true, &[]);
    n.advertise.set("http://127.0.0.1:18471".into()).unwrap();
    n.start();
    wait_for("the node to hear from the seed", || n.listed_by.lock().unwrap().contains_key(&seed));
    let got = n.listed_by.lock().unwrap().get(&seed).cloned().unwrap();
    n.stop();
    let _ = (std::fs::remove_dir_all(d0), std::fs::remove_dir_all(d1));
    got
}

#[test]
fn a_seed_that_fails_with_5xx_is_asked_again_soon_and_one_that_lacks_the_call_is_left_alone() {
    for (status, want) in [(502, "no answer"), (504, "no answer"), (400, "unknown call"), (405, "unknown call")] {
        assert_eq!(heard_with(&format!("hear-{status}"), status), want, "HTTP {status}");
    }
}
