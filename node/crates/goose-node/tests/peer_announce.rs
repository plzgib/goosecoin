//! P2P peer self-announcement (`--advertise`, `POST /p2p/peers`), pinned reachability verification,
//! anti-SSRF caller-IP binding, self-peering prevention, and backwards compatibility.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::client::fetch;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{versions_hash, Node, Options};
use goose_node::net::peers::{AnnounceAdmission, Peers};
use goose_node::net::server::ProxyNet;
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::params::Params;

const GENESIS: u64 = 1_800_000_000;

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("goose-peer-announce-{}-{n}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TestDir(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn easy_params() -> Arc<Params> {
    // Easy target so the block-relay test mines a real block in milliseconds.
    let tp = vec![
        "START_TARGET=57896044618658097711785492504343953926634992332820282019728792003956564819967".to_string(),
        "POW_LIMIT=57896044618658097711785492504343953926634992332820282019728792003956564819967".to_string(),
        "BLOCK_TIME=1".to_string(),
    ];
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i128;
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(now - 60)).unwrap()).unwrap())
}

fn fast_limits() -> NetLimits {
    NetLimits {
        sync_every: 0.12,
        rate_read: 500.0,
        rate_post: 200.0,
        ..NetLimits::default()
    }
}

fn start_public_node(
    name: &str,
    p: &Arc<Params>,
    lim: NetLimits,
    peers: Vec<String>,
    advertise: bool,
    allow_private: bool,
    discovery: bool,
    proxies: Vec<ProxyNet>,
) -> (Arc<Node>, String, TestDir) {
    let dir = TestDir::new(name);
    let core = Core::open(p.clone(), &dir.0, None, &[], U512::ZERO, Limits::default()).unwrap();
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: true,
        peers,
        proxies,
        allow_private,
        origins: vec![],
        alone: false,
        discovery,
        start_sync: true,
        clock_offset: 0,
    };
    let node = Node::new(core, lim, opts, Some(&dir.0)).unwrap();
    let url = format!("http://127.0.0.1:{}", node.port());
    if advertise {
        node.set_advertise(Some(url.clone())).unwrap();
    }
    node.start();
    (node, url, dir)
}

fn wait_for(what: &str, timeout: Duration, f: impl Fn() -> bool) {
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for: {what}");
}

fn get_peers(port: u16) -> Vec<String> {
    let (status, obj, _) = fetch(
        "http",
        "127.0.0.1",
        port,
        "GET",
        "/p2p/peers",
        None,
        65536,
        false,
        &NetLimits::default(),
    )
    .unwrap();
    assert_eq!(status, 200);
    obj["peers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

fn raw_post(port: u16, path: &str, extra_headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut resp = String::new();
    let _ = s.read_to_string(&mut resp);
    let status = resp
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);
    let body_out = resp.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    (status, body_out)
}

#[test]
fn three_seeds_and_six_community_nodes_mesh_without_self_peering() {
    let p = easy_params();
    let lim = fast_limits();

    // Start 3 seeds; wire them mutually after binding ephemeral ports.
    let mut seeds = Vec::new();
    let mut seed_urls = Vec::new();
    let mut dirs = Vec::new();
    for i in 0..3 {
        let (n, u, d) = start_public_node(&format!("seed-{i}"), &p, lim.clone(), vec![], true, true, true, vec![]);
        seeds.push(n);
        seed_urls.push(u);
        dirs.push(d);
    }
    for i in 0..3 {
        for (j, u) in seed_urls.iter().enumerate() {
            if i != j {
                seeds[i].peers.add_named(u).unwrap();
            }
        }
        seeds[i].sync.as_ref().unwrap().wake();
    }

    // Start 6 community nodes pointing ONLY at the 3 seeds.
    let mut nodes = Vec::new();
    let mut node_urls = Vec::new();
    for i in 0..6 {
        let (n, u, d) = start_public_node(
            &format!("comm-{i}"),
            &p,
            lim.clone(),
            seed_urls.clone(),
            true,
            true,
            true,
            vec![],
        );
        nodes.push(n);
        node_urls.push(u);
        dirs.push(d);
    }

    // Every seed must learn, verify, and advertise all 6 community nodes (and never itself).
    // (Default peers_answer_max is 32, well above 8; sample repeatedly in case of truncation.)
    wait_for("all seeds advertise all 6 community nodes", Duration::from_secs(25), || {
        seeds.iter().enumerate().all(|(i, s)| {
            let known = s.peers.known_urls();
            let advertised = get_peers(s.port());
            !known.contains(&seed_urls[i])
                && !advertised.contains(&seed_urls[i])
                && node_urls.iter().all(|u| known.contains(u) && advertised.contains(u))
        })
    });

    // Every community node must organically discover and actively peer with other community nodes,
    // with zero self-peering anywhere.
    wait_for("all 6 community nodes mesh with peers beyond seeds", Duration::from_secs(25), || {
        nodes.iter().enumerate().all(|(i, n)| {
            let active = n.peers.active_urls();
            let non_seed = active.iter().filter(|u| !seed_urls.contains(u)).count();
            !active.contains(&node_urls[i]) && non_seed >= 3
        })
    });

    for (i, s) in seeds.iter().enumerate() {
        assert!(!s.peers.known_urls().contains(&seed_urls[i]), "seed {i} learned itself");
    }
    for (i, n) in nodes.iter().enumerate() {
        assert!(!n.peers.known_urls().contains(&node_urls[i]), "community node {i} learned itself");
    }

    for n in nodes {
        n.stop();
    }
    for s in seeds {
        s.stop();
    }
}

#[test]
fn community_mesh_survives_all_seeds_dying_and_relays_blocks() {
    let p = easy_params();
    let lim = fast_limits();

    let mut seeds = Vec::new();
    let mut seed_urls = Vec::new();
    let mut dirs = Vec::new();
    for i in 0..3 {
        let (n, u, d) = start_public_node(&format!("surv-seed-{i}"), &p, lim.clone(), vec![], true, true, true, vec![]);
        seeds.push(n);
        seed_urls.push(u);
        dirs.push(d);
    }
    for i in 0..3 {
        for (j, u) in seed_urls.iter().enumerate() {
            if i != j {
                seeds[i].peers.add_named(u).unwrap();
            }
        }
    }

    let mut nodes = Vec::new();
    let mut node_urls = Vec::new();
    for i in 0..4 {
        let (n, u, d) = start_public_node(
            &format!("surv-comm-{i}"),
            &p,
            lim.clone(),
            seed_urls.clone(),
            true,
            true,
            true,
            vec![],
        );
        nodes.push(n);
        node_urls.push(u);
        dirs.push(d);
    }

    // Wait until every community node is meshed with every other community node.
    wait_for("community mesh formed", Duration::from_secs(25), || {
        nodes.iter().enumerate().all(|(i, n)| {
            let active = n.peers.active_urls();
            node_urls
                .iter()
                .enumerate()
                .all(|(j, u)| i == j || active.contains(u))
        })
    });

    // Kill ALL 3 seeds completely.
    for s in seeds {
        s.stop();
    }

    // Wait for community node 0 to be ready on the surviving mesh, then mine a block on node 0.
    let miner_addr = [0x42u8; 32];
    nodes[0].set_mining(true, 1, Some(miner_addr)).unwrap();
    wait_for("community node 0 mines block 1 with all seeds dead", Duration::from_secs(25), || {
        nodes[0].tip().height >= 1
    });
    nodes[0].set_mining(false, 1, None).unwrap();
    let mined_height = nodes[0].tip().height;
    let mined_tip = nodes[0].tip().id;

    // All other community nodes must receive the new block directly via the community mesh.
    wait_for("all surviving community nodes converge on mined block", Duration::from_secs(25), || {
        nodes[1..]
            .iter()
            .all(|n| n.tip().height == mined_height && n.tip().id == mined_tip)
    });

    for n in nodes {
        n.stop();
    }
}

#[test]
fn ssrf_ip_mismatch_rejected_with_zero_probe_hits() {
    let p = easy_params();
    let lim = fast_limits();

    // Victim listener on loopback that counts any inbound TCP connection.
    let victim = TcpListener::bind("127.0.0.1:0").unwrap();
    let victim_port = victim.local_addr().unwrap().port();
    victim.set_nonblocking(true).unwrap();
    let victim_hits = Arc::new(AtomicUsize::new(0));
    let stop_victim = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let vh = victim_hits.clone();
    let sv = stop_victim.clone();
    let victim_thread = std::thread::spawn(move || {
        while !sv.load(Ordering::SeqCst) {
            if let Ok((mut s, _)) = victim.accept() {
                vh.fetch_add(1, Ordering::SeqCst);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });

    // Trust 127.0.0.1 as a reverse proxy so X-Forwarded-For sets a distinct caller IP.
    let proxies = vec![ProxyNet::parse("127.0.0.1").unwrap()];
    let (node, _url, _dir) = start_public_node("ssrf", &p, lim, vec![], false, true, true, proxies);

    // Caller IP is 203.0.113.9, but announced URL points to 127.0.0.1:<victim_port>.
    let body = json!({"url": format!("http://127.0.0.1:{victim_port}")}).to_string();
    let (status, resp) = raw_post(node.port(), "/p2p/peers", &[("X-Forwarded-For", "203.0.113.9")], &body);
    assert_eq!(status, 400, "expected 400 ip_mismatch, got {status}: {resp}");

    // Also try announcing a non-matching IP directly without XFF (caller 127.0.0.1 vs 198.51.100.1).
    let body2 = json!({"url": "http://198.51.100.1:8475"}).to_string();
    let (status2, _) = raw_post(node.port(), "/p2p/peers", &[], &body2);
    assert_eq!(status2, 400);

    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(victim_hits.load(Ordering::SeqCst), 0, "SSRF victim must never be probed");
    assert!(get_peers(node.port()).is_empty());

    stop_victim.store(true, Ordering::SeqCst);
    let _ = victim_thread.join();
    node.stop();
}

#[test]
fn strict_mode_rejects_private_caller_and_private_advertise() {
    let p = easy_params();
    let lim = fast_limits();
    let (node, url, _dir) = start_public_node("strict", &p, lim, vec![], false, false, true, vec![]);

    // set_advertise refuses private IPs and localhost in strict mode.
    assert!(node.set_advertise(Some(url.clone())).is_err());
    assert!(node.set_advertise(Some("http://localhost:8475".into())).is_err());
    assert!(node.set_advertise(Some("http://10.0.0.5:8475".into())).is_err());
    assert!(node.set_advertise(Some("https://203.0.113.5:8475".into())).is_err()); // TEST-NET-3 is non-public
    assert!(node.set_advertise(Some("https://1.1.1.1:8475".into())).is_ok());

    // POST /p2p/peers from loopback 127.0.0.1 is rejected in strict mode.
    let body = json!({"url": url}).to_string();
    let (status, resp) = raw_post(node.port(), "/p2p/peers", &[], &body);
    assert_eq!(status, 400, "strict mode must reject private caller: {status} {resp}");

    node.stop();
}

#[test]
fn dead_and_wrong_chain_candidates_are_not_advertised() {
    let p = easy_params();
    let lim = fast_limits();
    let (node, _url, _dir) = start_public_node("bad-cand", &p, lim, vec![], false, true, true, vec![]);

    // 1. Dead port: bind then immediately drop listener so port refuses connections.
    let dead_port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let dead_url = format!("http://127.0.0.1:{dead_port}");
    let (status, resp) = raw_post(node.port(), "/p2p/peers", &[], &json!({"url": dead_url}).to_string());
    assert_eq!(status, 200, "dead port announce should queue probe: {resp}");
    let v: Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(v["accepted"], json!(true));

    wait_for("dead candidate probed and dropped", Duration::from_secs(10), || {
        node.peers.pending_probe_count() == 0
    });
    assert!(!node.peers.known_urls().contains(&dead_url));
    assert!(!get_peers(node.port()).contains(&dead_url));

    // 2. Wrong-chain fake peer (use a separate node so per-IP announce cooldown does not block).
    let (node2, _url2, _dir2) = start_public_node("wrong-chain", &p, fast_limits(), vec![], false, true, true, vec![]);
    let wrong_l = TcpListener::bind("127.0.0.1:0").unwrap();
    let wrong_port = wrong_l.local_addr().unwrap().port();
    let wrong_url = format!("http://127.0.0.1:{wrong_port}");
    let versions = goose_node::hex(&versions_hash(&p));
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = wrong_l.accept() {
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let bad_chain = "ab".repeat(32);
            let zero = "00".repeat(32);
            let body = format!(
                "{{\"ok\":true,\"proto\":1,\"chain_id\":\"{bad_chain}\",\"versions\":\"{versions}\",\"height\":\"0\",\"tip\":\"{zero}\",\"work\":\"0\",\"time\":\"{GENESIS}\"}}"
            );
            let _ = s.write_all(
                format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            );
        }
    });

    let (status2, resp2) = raw_post(node2.port(), "/p2p/peers", &[], &json!({"url": wrong_url}).to_string());
    assert_eq!(status2, 200, "{resp2}");
    wait_for("wrong-chain candidate probed and dropped", Duration::from_secs(10), || {
        node2.peers.pending_probe_count() == 0
    });
    assert!(!node2.peers.known_urls().contains(&wrong_url));
    assert!(!get_peers(node2.port()).contains(&wrong_url));

    // 3. Malformed /p2p/info (ok: false or mismatched versions) must also be rejected by probe.
    let (node3, _url3, _dir3) = start_public_node("bad-info", &p, fast_limits(), vec![], false, true, true, vec![]);
    let bad_l = TcpListener::bind("127.0.0.1:0").unwrap();
    let bad_port = bad_l.local_addr().unwrap().port();
    let bad_url = format!("http://127.0.0.1:{bad_port}");
    let good_chain = goose_node::hex(&p.chain_id());
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = bad_l.accept() {
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let bad_versions = "cd".repeat(32);
            let zero = "00".repeat(32);
            let body = format!(
                "{{\"ok\":true,\"proto\":1,\"chain_id\":\"{good_chain}\",\"versions\":\"{bad_versions}\",\"height\":\"0\",\"tip\":\"{zero}\",\"work\":\"0\",\"time\":\"{GENESIS}\"}}"
            );
            let _ = s.write_all(
                format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            );
        }
    });
    let (status3, resp3) = raw_post(node3.port(), "/p2p/peers", &[], &json!({"url": bad_url}).to_string());
    assert_eq!(status3, 200, "{resp3}");
    wait_for("mismatched-versions candidate probed and rejected", Duration::from_secs(10), || {
        node3.peers.pending_probe_count() == 0
    });
    assert!(!node3.peers.known_urls().contains(&bad_url));
    assert!(!get_peers(node3.port()).contains(&bad_url));

    node.stop();
    node2.stop();
    node3.stop();
}

#[test]
fn cooldown_and_verification_when_peers_out_is_full() {
    let p = easy_params();
    let mut seed_lim = fast_limits();
    seed_lim.peers_out = 2;

    // Two existing active peers filling both outbound slots on the seed.
    let (p1, u1, _d1) = start_public_node("full-p1", &p, fast_limits(), vec![], false, true, true, vec![]);
    let (p2, u2, _d2) = start_public_node("full-p2", &p, fast_limits(), vec![], false, true, true, vec![]);
    let (seed, _su, _sd) = start_public_node("full-seed", &p, seed_lim, vec![u1.clone(), u2.clone()], false, true, true, vec![]);

    wait_for("seed active slots filled", Duration::from_secs(10), || {
        seed.peers.count() == 2 && get_peers(seed.port()).len() == 2
    });

    // Third live community node announces itself while seed's peers_out is already full.
    let (p3, u3, _d3) = start_public_node("full-p3", &p, fast_limits(), vec![], false, true, true, vec![]);
    let (st1, resp1) = raw_post(seed.port(), "/p2p/peers", &[], &json!({"url": u3}).to_string());
    assert_eq!(st1, 200, "{resp1}");
    let v1: Value = serde_json::from_str(&resp1).unwrap();
    assert_eq!(v1["accepted"], json!(true));

    // Even though peers_out == 2 is full, p3 gets probed, verified, and advertised in /p2p/peers!
    wait_for("p3 verified and advertised despite full peers_out", Duration::from_secs(10), || {
        get_peers(seed.port()).contains(&u3)
    });
    assert_eq!(seed.peers.count(), 2, "active peer count must stay bounded by peers_out");

    // A second immediate announce from the same caller IP for another port hits 429 cooldown.
    let (st2, resp2) = raw_post(
        seed.port(),
        "/p2p/peers",
        &[],
        &json!({"url": format!("http://127.0.0.1:{}", p3.port().saturating_add(1))}).to_string(),
    );
    assert_eq!(st2, 429, "second immediate announce must hit cooldown: {resp2}");

    p3.stop();
    seed.stop();
    p2.stop();
    p1.stop();
}

#[test]
fn legacy_seed_404_is_backwards_compatible() {
    let p = easy_params();
    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&versions_hash(&p));
    let post_hits = Arc::new(AtomicUsize::new(0));
    let info_hits = Arc::new(AtomicUsize::new(0));

    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let stop_legacy = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ph = post_hits.clone();
    let ih = info_hits.clone();
    let sl = stop_legacy.clone();
    l.set_nonblocking(true).unwrap();
    let legacy_thread = std::thread::spawn(move || {
        let zero = "00".repeat(32);
        while !sl.load(Ordering::SeqCst) {
            let Ok((mut s, _)) = l.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0u8; 4096];
            let k = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..k]);
            let (status, body) = if req.starts_with("GET /p2p/info") {
                ih.fetch_add(1, Ordering::SeqCst);
                (
                    200,
                    format!(
                        "{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"0\",\"tip\":\"{zero}\",\"work\":\"0\",\"time\":\"{GENESIS}\"}}"
                    ),
                )
            } else if req.starts_with("GET /p2p/waiting") {
                (200, "{\"ok\":true,\"txs\":[],\"snapshot\":null}".to_string())
            } else if req.starts_with("GET /p2p/peers") {
                (200, "{\"ok\":true,\"peers\":[]}".to_string())
            } else if req.starts_with("POST /p2p/peers") {
                ph.fetch_add(1, Ordering::SeqCst);
                (404, "{\"ok\":false,\"error\":\"not_found\",\"detail\":\"no such call\"}".to_string())
            } else {
                (404, "{\"ok\":false}".to_string())
            };
            let _ = s.write_all(
                format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            );
        }
    });

    let legacy_url = format!("http://127.0.0.1:{port}");
    let (node, _u, _d) = start_public_node(
        "legacy-client",
        &p,
        fast_limits(),
        vec![legacy_url.clone()],
        true,
        true,
        true,
        vec![],
    );

    // Wait for several poll cycles against the legacy 404 seed.
    wait_for("at least 5 polls against legacy seed", Duration::from_secs(15), || {
        info_hits.load(Ordering::SeqCst) >= 5
    });

    assert_eq!(post_hits.load(Ordering::SeqCst), 1, "POST /p2p/peers must stop after first 404");
    let healthy = node
        .peers
        .with(&legacy_url, |peer| peer.connected && peer.fails == 0 && peer.announce_unsupported)
        .unwrap_or(false);
    assert!(healthy, "legacy seed must stay connected with 0 failures and announce_unsupported=true");

    stop_legacy.store(true, Ordering::SeqCst);
    let _ = legacy_thread.join();
    node.stop();
}

#[test]
fn non_public_and_no_discovery_gate_peers_post() {
    let p = easy_params();
    let lim = fast_limits();

    // 1. Non-public node refuses both set_advertise and POST /p2p/peers.
    let dir1 = TestDir::new("non-public");
    let core1 = Core::open(p.clone(), &dir1.0, None, &[], U512::ZERO, Limits::default()).unwrap();
    let opts1 = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: false,
        peers: vec![],
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: false,
        discovery: true,
        start_sync: true,
        clock_offset: 0,
    };
    let priv_node = Node::new(core1, lim.clone(), opts1, Some(&dir1.0)).unwrap();
    assert!(priv_node.set_advertise(Some("http://127.0.0.1:8475".into())).is_err());
    priv_node.start();
    let (st_priv, _) = raw_post(priv_node.port(), "/p2p/peers", &[], "{\"url\":\"http://127.0.0.1:8475\"}");
    assert_eq!(st_priv, 404);
    priv_node.stop();

    // 2. Public node with --no-discovery returns 404 on POST /p2p/peers.
    let (nodisc, _u, _d2) = start_public_node("no-disc", &p, lim.clone(), vec![], false, true, false, vec![]);
    let (st_nd, _) = raw_post(nodisc.port(), "/p2p/peers", &[], "{\"url\":\"http://127.0.0.1:8475\"}");
    assert_eq!(st_nd, 404);
    nodisc.stop();

    // 3. Public node with discovery on rejects query params on POST /p2p/peers.
    let (pubn, _u3, _d3) = start_public_node("q-check", &p, lim, vec![], false, true, true, vec![]);
    let (st_q, _) = raw_post(pubn.port(), "/p2p/peers?extra=1", &[], "{\"url\":\"http://127.0.0.1:8475\"}");
    assert_eq!(st_q, 400);
    pubn.stop();
}

#[test]
fn upstream_400_method_not_allowed_is_backwards_compatible() {
    let p = easy_params();
    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&versions_hash(&p));
    let post_hits = Arc::new(AtomicUsize::new(0));
    let info_hits = Arc::new(AtomicUsize::new(0));

    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ph = post_hits.clone();
    let ih = info_hits.clone();
    let sf = stop_flag.clone();
    l.set_nonblocking(true).unwrap();
    let th = std::thread::spawn(move || {
        let zero = "00".repeat(32);
        while !sf.load(Ordering::SeqCst) {
            let Ok((mut s, _)) = l.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0u8; 4096];
            let k = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..k]);
            let (status, body) = if req.starts_with("GET /p2p/info") {
                ih.fetch_add(1, Ordering::SeqCst);
                (
                    200,
                    format!(
                        "{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"0\",\"tip\":\"{zero}\",\"work\":\"0\",\"time\":\"{GENESIS}\"}}"
                    ),
                )
            } else if req.starts_with("GET /p2p/waiting") {
                (200, "{\"ok\":true,\"txs\":[],\"snapshot\":null}".to_string())
            } else if req.starts_with("GET /p2p/peers") {
                (200, "{\"ok\":true,\"peers\":[]}".to_string())
            } else if req.starts_with("POST /p2p/peers") {
                // Exact response returned by unpatched upstream goosenode (server.rs:892).
                ph.fetch_add(1, Ordering::SeqCst);
                (
                    400,
                    "{\"ok\":false,\"error\":\"bad_request\",\"detail\":\"method not allowed for this call\"}".to_string(),
                )
            } else {
                (404, "{\"ok\":false}".to_string())
            };
            let _ = s.write_all(
                format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });

    let legacy_url = format!("http://127.0.0.1:{port}");
    let (node, _u, _d) = start_public_node(
        "upstream-400-client",
        &p,
        fast_limits(),
        vec![legacy_url.clone()],
        true,
        true,
        true,
        vec![],
    );
    wait_for("at least 5 polls against upstream-400 seed", Duration::from_secs(15), || {
        info_hits.load(Ordering::SeqCst) >= 5
    });
    assert_eq!(post_hits.load(Ordering::SeqCst), 1, "POST /p2p/peers must stop after 400 method not allowed");
    let healthy = node
        .peers
        .with(&legacy_url, |peer| peer.connected && peer.fails == 0 && peer.announce_unsupported)
        .unwrap_or(false);
    assert!(healthy);

    stop_flag.store(true, Ordering::SeqCst);
    let _ = th.join();
    node.stop();
}

#[test]
fn ipv6_slash64_prefix_quotas_and_unverified_never_evict_proven_peers() {
    let lim = NetLimits { peers_known: 16, peers_out: 4, ..NetLimits::default() };
    let peers = Peers::new(lim, false, 0);

    // Fill all 16 slots with proven organic peers.
    let mut organic = Vec::new();
    for i in 0..16 {
        let u = format!("http://{}.2.3.4:8470", 20 + i);
        assert!(peers.learn(&u, &format!("http://teacher{}.example", i / 4)));
        peers.ok(&u, Some(&format!("{}.2.3.4", 20 + i)));
        organic.push(u);
    }
    assert_eq!(peers.known_urls().len(), 16);

    // 1. IPv6 /64 cooldown: second distinct host in the same /64 is rate-limited.
    let v6_a = IpAddr::V6("2606:4700:100:1::1".parse::<Ipv6Addr>().unwrap());
    let v6_b = IpAddr::V6("2606:4700:100:1::2".parse::<Ipv6Addr>().unwrap());
    assert_eq!(
        peers.enqueue_announce("http://[2606:4700:100:1::1]:8470", v6_a, 300.0, 60.0),
        AnnounceAdmission::Queued
    );
    // While v6_a is still in pending_probes, v6_b in the same /64 is rejected as Busy before consuming tokens.
    assert_eq!(
        peers.enqueue_announce("http://[2606:4700:100:1::2]:8470", v6_b, 300.0, 60.0),
        AnnounceAdmission::Busy
    );
    // Even after v6_a finishes probing (unverified/failed), v6_b in the SAME /64 hits 60s RateLimited!
    let probe = peers.take_probe().unwrap();
    assert!(!peers.finish_probe(&probe, None, false, false));
    assert_eq!(
        peers.enqueue_announce("http://[2606:4700:100:1::2]:8470", v6_b, 300.0, 60.0),
        AnnounceAdmission::RateLimited
    );

    // 2. Unverified candidates NEVER enter `known` and NEVER evict any proven organic peer.
    let known = peers.known_urls();
    for u in &organic {
        assert!(known.contains(u), "organic proven peer {u} was evicted by unverified announce");
    }

    // 3. Global admission token bucket bounds bursts across distinct /64 prefixes.
    let mut queued = 0usize;
    let mut rate_limited = 0usize;
    for i in 10..40u16 {
        let ip = IpAddr::V6(format!("2606:4700:{i:x}:1::1").parse::<Ipv6Addr>().unwrap());
        let u = format!("http://[2606:4700:{i:x}:1::1]:8470");
        match peers.enqueue_announce(&u, ip, 300.0, 60.0) {
            AnnounceAdmission::Queued => queued += 1,
            AnnounceAdmission::RateLimited => rate_limited += 1,
            other => panic!("unexpected admission {other:?}"),
        }
    }
    assert!(queued <= 16, "global burst must be bounded: queued={queued}");
    assert!(rate_limited >= 10, "excess distinct-prefix burst must hit global rate limit");

    // 4. Announced-peer cap (peers_known / 2 = 8) reserves half of `known` for organic/named peers.
    let peers2 = Peers::new(NetLimits { peers_known: 16, peers_out: 4, ..NetLimits::default() }, false, 0);
    let mut admitted = 0usize;
    for i in 1..20u8 {
        let ip = IpAddr::V4(Ipv4Addr::new(45, i, 10, 1));
        let u = format!("http://45.{i}.10.1:8470");
        if peers2.enqueue_announce(&u, ip, 300.0, 0.0) == AnnounceAdmission::Queued {
            let pr = peers2.take_probe().unwrap();
            if peers2.finish_probe(&pr, Some(ip), true, false) {
                admitted += 1;
            }
        }
    }
    assert_eq!(admitted, 8, "announced peers must cap at peers_known / 2");
}

#[test]
fn self_address_filtering_removes_named_self_and_canonical_ipv6_aliases() {
    let peers = Peers::new(NetLimits::default(), false, 0);
    // Even if a self-peer was added as named BEFORE set_self_url, set_self_url removes it.
    peers.add_named("http://[2606:4700:0000:0000:0000:0000:0000:0001]:8475").unwrap();
    assert_eq!(peers.known_urls().len(), 1);
    peers.set_self_url(Some("http://[2606:4700::1]:8475"));
    assert!(peers.known_urls().is_empty(), "named self-peer (IPv6 alias) must be purged");
    assert!(peers.active_urls().is_empty());

    // add_named refuses canonical self; learn refuses canonical self and IPv4-mapped alias.
    assert!(peers.add_named("http://[2606:4700:0:0::1]:8475").is_err());
    assert!(!peers.learn("http://[2606:4700::0:1]:8475", "http://seed.example"));

    let peers_v4 = Peers::new(NetLimits::default(), false, 0);
    peers_v4.set_self_url(Some("http://1.1.1.1:8475"));
    assert!(!peers_v4.learn("http://[::ffff:1.1.1.1]:8475", "http://seed.example"));
    assert!(peers_v4.add_named("http://1.1.1.1:8475").is_err());
}

#[test]
fn shuffled_peers_answer_respects_cap_and_covers_all_peers() {
    let lim = NetLimits { peers_answer_max: 4, ..NetLimits::default() };
    let peers = Peers::new(lim, false, 0);
    let mut expected = Vec::new();
    for i in 0..12 {
        let ip = format!("{}.9.9.9", 30 + i);
        let u = format!("http://{ip}:8470");
        assert!(peers.learn(&u, &format!("http://teacher{}.example", i / 4)));
        peers.ok(&u, Some(&ip));
        expected.push(u);
    }
    let mut seen = HashSet::new();
    for _ in 0..60 {
        let ans = peers.addresses_for_answer();
        assert_eq!(ans.len(), 4, "answers must obey peers_answer_max");
        seen.extend(ans);
    }
    for u in &expected {
        assert!(seen.contains(u), "shuffled /p2p/peers failed to cover {u}");
    }
}

#[test]
fn adversarial_x_forwarded_for_handling() {
    let p = easy_params();
    let lim = fast_limits();

    // 1. Direct client (NO --proxy configured) sending spoofed X-Forwarded-For is IGNORED:
    //    caller IP remains real socket IP 127.0.0.1, so announcing 203.0.113.55 fails with 400!
    let (direct, _du, _dd) = start_public_node("xff-direct", &p, lim.clone(), vec![], false, true, true, vec![]);
    let (st_untrusted, _) = raw_post(
        direct.port(),
        "/p2p/peers",
        &[("X-Forwarded-For", "203.0.113.55")],
        "{\"url\":\"http://203.0.113.55:8475\"}",
    );
    assert_eq!(st_untrusted, 400, "untrusted client XFF must be ignored");
    direct.stop();

    // 2. Trusted proxy (--proxy 127.0.0.1):
    let proxies = vec![ProxyNet::parse("127.0.0.1").unwrap()];
    let (proxied, _pu, _pd) = start_public_node("xff-trusted", &p, lim, vec![], false, true, true, proxies);

    // 2a. Multi-hop XFF ("attacker_spoof, real_client"): rightmost hop (198.51.100.7) is selected,
    //     so announcing attacker_spoof (203.0.113.9) is rejected with 400.
    let (st_spoof, _) = raw_post(
        proxied.port(),
        "/p2p/peers",
        &[("X-Forwarded-For", "203.0.113.9, 198.51.100.7")],
        "{\"url\":\"http://203.0.113.9:8475\"}",
    );
    assert_eq!(st_spoof, 400, "rightmost XFF hop must win over attacker-supplied leftmost hop");

    // 2b. Malformed XFF fails closed with 400.
    let (st_bad, _) = raw_post(
        proxied.port(),
        "/p2p/peers",
        &[("X-Forwarded-For", "not-an-ip")],
        "{\"url\":\"http://127.0.0.1:8475\"}",
    );
    assert_eq!(st_bad, 400, "malformed XFF must fail closed");

    // 2c. IPv4-mapped IPv6 XFF (::ffff:127.0.0.1) normalizes to 127.0.0.1 and matches literal IPv4.
    let (live, live_url, _ld) = start_public_node("xff-live", &p, fast_limits(), vec![], false, true, true, vec![]);
    let (st_mapped, resp_mapped) = raw_post(
        proxied.port(),
        "/p2p/peers",
        &[("X-Forwarded-For", "::ffff:127.0.0.1")],
        &json!({"url": live_url}).to_string(),
    );
    assert_eq!(st_mapped, 200, "IPv4-mapped XFF must normalize cleanly: {resp_mapped}");
    wait_for("mapped XFF peer probed and advertised", Duration::from_secs(10), || {
        get_peers(proxied.port()).contains(&live_url)
    });

    live.stop();
    proxied.stop();
}

#[test]
fn non_blocking_http_on_unresolvable_hostname_and_503_when_queue_full() {
    let p = easy_params();
    // 1. Slow/unresolvable hostname returns immediately from POST /p2p/peers without blocking HTTP worker.
    let (node, _u, _d) = start_public_node("async-dns", &p, fast_limits(), vec![], false, true, true, vec![]);
    let t0 = Instant::now();
    let (st, resp) = raw_post(
        node.port(),
        "/p2p/peers",
        &[],
        "{\"url\":\"http://nonexistent.invalid:8475\"}",
    );
    assert_eq!(st, 200, "{resp}");
    assert!(t0.elapsed() < Duration::from_secs(2), "POST /p2p/peers must never block on DNS");
    node.stop();

    // 2. Strict mode: while 1 probe from an IPv6 /64 is pending (sync off), a second announce from
    //    the same /64 returns 503 Busy (not 200 accepted:false) without consuming cooldown tokens.
    let dir_s = TestDir::new("q-busy-strict");
    let core_s = Core::open(p.clone(), &dir_s.0, None, &[], U512::ZERO, Limits::default()).unwrap();
    let opts_s = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: true,
        peers: vec![],
        proxies: vec![ProxyNet::parse("127.0.0.1").unwrap()],
        allow_private: false,
        origins: vec![],
        alone: false,
        discovery: true,
        start_sync: false,
        clock_offset: 0,
    };
    let ns = Node::new(core_s, fast_limits(), opts_s, Some(&dir_s.0)).unwrap();
    ns.start();
    let (st1, _) = raw_post(
        ns.port(),
        "/p2p/peers",
        &[("X-Forwarded-For", "2606:4700:200:1::1")],
        "{\"url\":\"http://[2606:4700:200:1::1]:8475\"}",
    );
    assert_eq!(st1, 200);
    let (st2, _) = raw_post(
        ns.port(),
        "/p2p/peers",
        &[("X-Forwarded-For", "2606:4700:200:1::2")],
        "{\"url\":\"http://[2606:4700:200:1::2]:8475\"}",
    );
    assert_eq!(st2, 503, "second pending probe from same IPv6 /64 must return 503 Busy");
    ns.stop();
}
