//! Regression tests for sync fork push-behind, reorg-safe multi-round locate,
//! and heaviest-branch body-fetch ordering.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{versions_hash, Node, Options};
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::codec;
use goose_rules::params::Params;
use goose_rules::pow;
use serde_json::{json, Value};

const START_TARGET: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;

fn params() -> Arc<Params> {
    let tp = vec![
        format!("START_TARGET={START_TARGET}"),
        format!("POW_LIMIT={POW_LIMIT}"),
    ];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-sync-followup-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mine(core: &mut Core, miner: [u8; 32], now: u64) -> Vec<u8> {
    let p = core.params.clone();
    let t = core.template(miner, &[], now, 0).unwrap();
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

fn read_http(stream: &mut std::net::TcpStream) -> Option<(String, String, String)> {
    let mut buf = vec![0u8; 65536];
    let mut got = 0usize;
    let head_end = loop {
        if let Some(pos) = buf[..got].windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        match stream.read(&mut buf[got..]) {
            Ok(0) | Err(_) => return None,
            Ok(n) => got += n,
        }
        if got == buf.len() {
            buf.resize(buf.len() * 2, 0);
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let cl: usize = lines
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length").then(|| v.trim().parse().ok()).flatten()
        })
        .unwrap_or(0);
    while got < head_end + cl {
        if got == buf.len() {
            buf.resize(head_end + cl, 0);
        }
        match stream.read(&mut buf[got..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    let body = String::from_utf8_lossy(&buf[head_end..got.min(head_end + cl)]).to_string();
    Some((method, path, body))
}

fn write_json(stream: &mut std::net::TcpStream, status: u16, body: &Value) {
    let b = body.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
        b.len()
    );
}

#[test]
fn push_behind_converges_across_deep_fork() {
    let p = params();
    let d_a = temp_dir("push-a");
    let d_b = temp_dir("push-b");
    let mut core_a = Core::open(p.clone(), &d_a, None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut core_b = Core::open(p.clone(), &d_b, None, &[], U512::ZERO, Limits::default()).unwrap();

    for k in 1..=1500u64 {
        let blk = mine(&mut core_a, [0x11; 32], GENESIS + 30 * k);
        assert_eq!(core_b.offer_block(&None, &blk, GENESIS + 30 * k).unwrap().status, "accepted");
    }
    for k in 1501..=3900u64 {
        mine(&mut core_b, [0x22; 32], GENESIS + 30 * k);
    }
    for k in 1501..=4200u64 {
        mine(&mut core_a, [0x33; 32], GENESIS + 30 * k);
    }
    let want_tip = core_a.tip.id;
    let real = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let clock_offset = (GENESIS + 30 * 4205) as i64 - real as i64;

    let lim_b = NetLimits {
        rate_read: 5000.0,
        rate_post: 5000.0,
        ..NetLimits::default()
    };
    let node_b = Node::new(
        core_b,
        lim_b,
        Options {
            host: "127.0.0.1".into(),
            port: 0,
            public: true,
            peers: vec![],
            proxies: vec![],
            allow_private: true,
            origins: vec![],
            alone: true,
            discovery: false,
            start_sync: false,
            clock_offset,
        },
        Some(&d_b),
    )
    .unwrap();
    node_b.start();
    let url_b = format!("http://127.0.0.1:{}", node_b.port());

    let lim_a = NetLimits {
        sync_every: 0.3,
        rate_read: 5000.0,
        rate_post: 5000.0,
        ..NetLimits::default()
    };
    let node_a = Node::new(
        core_a,
        lim_a,
        Options {
            host: "127.0.0.1".into(),
            port: 0,
            public: true,
            peers: vec![url_b],
            proxies: vec![],
            allow_private: true,
            origins: vec![],
            alone: false,
            discovery: false,
            start_sync: true,
            clock_offset,
        },
        Some(&d_a),
    )
    .unwrap();
    node_a.start();

    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if node_b.tip().height == 4200 && node_b.tip().id == want_tip {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let got_h = node_b.tip().height;
    let got_id = node_b.tip().id;

    node_a.stop();
    node_b.stop();
    let _ = std::fs::remove_dir_all(&d_a);
    let _ = std::fs::remove_dir_all(&d_b);

    assert_eq!(got_h, 4200, "passive peer B did not converge via push_behind");
    assert_eq!(got_id, want_tip);
}

#[test]
fn reorg_during_locate_does_not_penalize_honest_peer() {
    let p = params();
    let d_a = temp_dir("reorg-a");
    let d_alt = temp_dir("reorg-alt");
    let mut core_a = Core::open(p.clone(), &d_a, None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut core_alt = Core::open(p.clone(), &d_alt, None, &[], U512::ZERO, Limits::default()).unwrap();

    for k in 1..=35u64 {
        mine(&mut core_a, [0x11; 32], GENESIS + 30 * k);
    }
    let mut alt_blocks = Vec::new();
    let mut alt_headers = Vec::new();
    for k in 1..=38u64 {
        let blk = mine(&mut core_alt, [0x99; 32], GENESIS + 30 * k);
        alt_headers.push(blk[..codec::HEADER_LEN].to_vec());
        alt_blocks.push(blk);
    }
    let gen_id = core_a.id_at(0).unwrap().unwrap();
    let b1_id_at_4 = core_a.id_at(4).unwrap().unwrap();
    let chain_hex = goose_node::hex(&p.chain_id());
    let versions_hex = goose_node::hex(&versions_hash(&p));
    let tip_work_high = core_alt.tip.work.add(&U512::from_u64(1000)).to_decimal();
    let alt_tip_id_hex = goose_node::hex(&core_alt.tip.id);

    let real = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let clock_offset = (GENESIS + 30 * 45) as i64 - real as i64;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let peer_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let node_holder: Arc<Mutex<Option<Arc<Node>>>> = Arc::new(Mutex::new(None));
    let nh_srv = node_holder.clone();
    let locate_calls = Arc::new(AtomicUsize::new(0));
    let lc_srv = locate_calls.clone();
    let headers_calls = Arc::new(AtomicUsize::new(0));
    let hc_srv = headers_calls.clone();
    let b1_4_hex = goose_node::hex(&b1_id_at_4);
    let gen_hex = goose_node::hex(&gen_id);
    let now_reorg = GENESIS + 30 * 40;
    let stop_srv = Arc::new(AtomicBool::new(false));
    let stop_srv_c = stop_srv.clone();

    let srv = std::thread::spawn(move || {
        let _ = listener.set_nonblocking(true);
        while !stop_srv_c.load(Ordering::Relaxed) {
            let Ok((mut s, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let Some((_m, path, body)) = read_http(&mut s) else { continue };
            if path == "/p2p/info" {
                write_json(
                    &mut s,
                    200,
                    &json!({
                        "chain_id": chain_hex, "proto": 1, "height": "40",
                        "work": tip_work_high, "tip": alt_tip_id_hex,
                        "time": (GENESIS + 30 * 40).to_string(),
                        "versions": versions_hex, "nonce": "deadbeefdeadbeefdeadbeefdeadbeef"
                    }),
                );
            } else if path == "/p2p/locate" {
                let n = lc_srv.fetch_add(1, Ordering::SeqCst);
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let ids: Vec<String> = v["ids"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                if n == 0 && ids.contains(&b1_4_hex) {
                    if let Some(node_a) = nh_srv.lock().unwrap().clone() {
                        let hdrs = alt_headers.clone();
                        let _ = node_a.with_core(10.0, move |c| c.offer_headers(&None, &hdrs, now_reorg));
                        for blk in &alt_blocks {
                            let b = blk.clone();
                            let _ = node_a.with_core(10.0, move |c| c.offer_block(&None, &b, now_reorg));
                        }
                    }
                    write_json(&mut s, 200, &json!({"id": b1_4_hex, "height": "4"}));
                } else {
                    write_json(&mut s, 200, &json!({"id": gen_hex, "height": "0"}));
                }
            } else if path.starts_with("/p2p/headers") {
                hc_srv.fetch_add(1, Ordering::SeqCst);
                write_json(&mut s, 200, &json!({"headers": []}));
            } else {
                write_json(&mut s, 200, &json!({"headers": [], "txs": [], "snapshot": null}));
            }
        }
    });

    let node_a = Node::new(
        core_a,
        NetLimits { headers_max: 10, sync_every: 5.0, ..NetLimits::default() },
        Options {
            host: "127.0.0.1".into(),
            port: 0,
            public: false,
            peers: vec![peer_url.clone()],
            proxies: vec![],
            allow_private: true,
            origins: vec![],
            alone: false,
            discovery: false,
            start_sync: true,
            clock_offset,
        },
        Some(&d_a),
    )
    .unwrap();
    *node_holder.lock().unwrap() = Some(node_a.clone());
    node_a.start();

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if locate_calls.load(Ordering::SeqCst) >= 1 && node_a.tip().height == 38 {
            break;
        }
        let pts = node_a.peers.with(&peer_url, |p| p.points).unwrap_or(0);
        if pts > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    let tip_h = node_a.tip().height;
    let locates = locate_calls.load(Ordering::SeqCst);
    let headers = headers_calls.load(Ordering::SeqCst);
    let points = node_a.peers.with(&peer_url, |p| p.points).unwrap_or(999);
    node_a.stop();
    stop_srv.store(true, Ordering::Relaxed);
    let _ = srv.join();
    let _ = std::fs::remove_dir_all(&d_a);
    let _ = std::fs::remove_dir_all(&d_alt);

    assert_eq!(tip_h, 38, "node_a must have reorged onto alt branch during locate");
    assert_eq!(locates, 1, "refine_gap must abort cleanly on reorg without sending a stale gap locate");
    assert_eq!(headers, 0, "refine_gap must skip stale locate result rather than requesting headers from stale height");
    assert_eq!(points, 0, "honest peer must receive zero penalty on local reorg; points={points}");
}

#[test]
fn bodies_preserves_heaviest_branch_priority_over_lower_weaker_branch() {
    let p = params();
    let d_x = temp_dir("prio-x");
    let d_y = temp_dir("prio-y");
    let d_dst = temp_dir("prio-dst");
    let mut src_x = Core::open(p.clone(), &d_x, None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut src_y = Core::open(p.clone(), &d_y, None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut dst = Core::open(p.clone(), &d_dst, None, &[], U512::ZERO, Limits::default()).unwrap();

    let b1 = mine(&mut src_x, [0x01; 32], GENESIS + 30);
    assert_eq!(src_y.offer_block(&None, &b1, GENESIS + 30).unwrap().status, "accepted");
    assert_eq!(dst.offer_block(&None, &b1, GENESIS + 30).unwrap().status, "accepted");

    let mut x_hdrs = Vec::new();
    for k in 2..=8u64 {
        let blk = mine(&mut src_x, [0x11; 32], GENESIS + 30 * k);
        x_hdrs.push(blk[..codec::HEADER_LEN].to_vec());
    }
    let mut y_hdrs = Vec::new();
    for k in 2..=12u64 {
        let blk = mine(&mut src_y, [0x22; 32], GENESIS + 30 * k);
        if k <= 5 {
            assert_eq!(dst.offer_block(&None, &blk, GENESIS + 30 * k).unwrap().status, "accepted");
        }
        y_hdrs.push(blk[..codec::HEADER_LEN].to_vec());
    }

    let chain_hex = goose_node::hex(&p.chain_id());
    let versions_hex = goose_node::hex(&versions_hash(&p));
    let tip_hex = goose_node::hex(&dst.tip.id);
    let tip_work = dst.tip.work.to_decimal();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let peer_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let first_blocks_from: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let fbf = first_blocks_from.clone();
    let stop_srv = Arc::new(AtomicBool::new(false));
    let stop_srv_c = stop_srv.clone();

    let srv = std::thread::spawn(move || {
        let _ = listener.set_nonblocking(true);
        while !stop_srv_c.load(Ordering::Relaxed) {
            let Ok((mut s, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let Some((_m, path, _body)) = read_http(&mut s) else { continue };
            if path == "/p2p/info" {
                write_json(
                    &mut s,
                    200,
                    &json!({
                        "chain_id": chain_hex, "proto": 1, "height": "5",
                        "work": tip_work, "tip": tip_hex,
                        "time": (GENESIS + 30 * 12).to_string(),
                        "versions": versions_hex, "nonce": "feedfacefeedfacefeedfacefeedface"
                    }),
                );
            } else if path.starts_with("/p2p/blocks?") {
                let mut g = fbf.lock().unwrap();
                if g.is_none() {
                    *g = Some(path);
                }
                write_json(&mut s, 200, &json!({"blocks": []}));
            } else if path.starts_with("/p2p/block?") {
                write_json(&mut s, 404, &json!({"error": "not_found"}));
            } else {
                write_json(&mut s, 200, &json!({"txs": [], "snapshot": null}));
            }
        }
    });

    // Seed dst with both competing header branches from peer_url
    let peer = Some(peer_url.clone());
    let now = GENESIS + 30 * 20;
    assert_eq!(dst.offer_headers(&peer, &x_hdrs, now).unwrap().status, "accepted");
    assert_eq!(dst.offer_headers(&peer, &y_hdrs, now).unwrap().status, "accepted");

    let real = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let node = Node::new(
        dst,
        NetLimits { sync_every: 0.1, ..NetLimits::default() },
        Options {
            host: "127.0.0.1".into(),
            port: 0,
            public: false,
            peers: vec![peer_url],
            proxies: vec![],
            allow_private: true,
            origins: vec![],
            alone: false,
            discovery: false,
            start_sync: true,
            clock_offset: (GENESIS + 30 * 20) as i64 - real as i64,
        },
        Some(&d_dst),
    )
    .unwrap();
    node.start();

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if first_blocks_from.lock().unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let got_path = first_blocks_from.lock().unwrap().clone();

    node.stop();
    stop_srv.store(true, Ordering::Relaxed);
    let _ = srv.join();
    let _ = std::fs::remove_dir_all(&d_x);
    let _ = std::fs::remove_dir_all(&d_y);
    let _ = std::fs::remove_dir_all(&d_dst);

    let got_path = got_path.expect("node never requested /p2p/blocks");
    assert!(
        got_path.starts_with("/p2p/blocks?from=6&"),
        "expected first /p2p/blocks request to fetch heaviest branch starting at height 6, got {got_path}"
    );
}

#[test]
fn push_behind_accepts_deep_fork_headers_under_default_rate_post() {
    // Proves exact-fork locate before POST /p2p/headers avoids dropped-header burst penalties under
    // NetLimits::default() POST rate limits (rate_post=5.0, burst_factor=2.0).
    let p = params();
    let d_a = temp_dir("def-rate-a");
    let d_b = temp_dir("def-rate-b");
    let mut core_a = Core::open(p.clone(), &d_a, None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut core_b = Core::open(p.clone(), &d_b, None, &[], U512::ZERO, Limits::default()).unwrap();

    for k in 1..=1500u64 {
        let blk = mine(&mut core_a, [0x11; 32], GENESIS + 30 * k);
        assert_eq!(core_b.offer_block(&None, &blk, GENESIS + 30 * k).unwrap().status, "accepted");
    }
    for k in 1501..=3900u64 {
        mine(&mut core_b, [0x22; 32], GENESIS + 30 * k);
    }
    for k in 1501..=4200u64 {
        mine(&mut core_a, [0x33; 32], GENESIS + 30 * k);
    }
    let want_tip = core_a.tip.id;
    let real = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let clock_offset = (GENESIS + 30 * 4205) as i64 - real as i64;

    let node_b = Node::new(
        core_b,
        NetLimits::default(),
        Options {
            host: "127.0.0.1".into(),
            port: 0,
            public: true,
            peers: vec![],
            proxies: vec![],
            allow_private: true,
            origins: vec![],
            alone: true,
            discovery: false,
            start_sync: false,
            clock_offset,
        },
        Some(&d_b),
    )
    .unwrap();
    node_b.start();
    let url_b = format!("http://127.0.0.1:{}", node_b.port());

    let node_a = Node::new(
        core_a,
        NetLimits { sync_every: 0.3, ..NetLimits::default() },
        Options {
            host: "127.0.0.1".into(),
            port: 0,
            public: true,
            peers: vec![url_b],
            proxies: vec![],
            allow_private: true,
            origins: vec![],
            alone: false,
            discovery: false,
            start_sync: true,
            clock_offset,
        },
        Some(&d_a),
    )
    .unwrap();
    node_a.start();

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut accepted = false;
    while Instant::now() < deadline {
        if node_b.with_core(2.0, move |c| Ok(c.missing.contains_key(&want_tip))).unwrap_or(false)
            || node_b.tip().id == want_tip
        {
            accepted = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    node_a.stop();
    node_b.stop();
    let _ = std::fs::remove_dir_all(&d_a);
    let _ = std::fs::remove_dir_all(&d_b);

    assert!(accepted, "deep-fork headers were not accepted by passive peer under default rate_post limits");
}

#[test]
fn wanted_for_keeps_phase1_and_phase3_ahead_before_reserved_other() {
    // Exercises all three phases of Core::wanted_for with a small wanted_batch (8: 75% ahead=6, 25% reserve=2,
    // only 1 weaker-branch body available so phase 3 appends a 7th ahead body).
    let p = params();
    let d_x = temp_dir("w3-x");
    let d_y = temp_dir("w3-y");
    let d_dst = temp_dir("w3-dst");
    let mut src_x = Core::open(p.clone(), &d_x, None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut src_y = Core::open(p.clone(), &d_y, None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut lim = Limits::default();
    lim.wanted_batch = 8;
    let mut dst = Core::open(p.clone(), &d_dst, None, &[], U512::ZERO, lim).unwrap();

    let b1 = mine(&mut src_x, [0x01; 32], GENESIS + 30);
    assert_eq!(src_y.offer_block(&None, &b1, GENESIS + 30).unwrap().status, "accepted");
    assert_eq!(dst.offer_block(&None, &b1, GENESIS + 30).unwrap().status, "accepted");

    // Weaker branch X: 1 missing body at height 2 (plus tip at 2 so it forks off 1 with just 1 missing body!)
    // Actually make dst tip height 3 on Y, X has height 2..5 (take bodies 2,3,4 so only 1 missing at height 5? Even simpler:
    // give X heights 2..4 so X has 3 headers, feed dst bodies 2 and 3 on X? No, tip=2 on Y, X has 2..4 -> 3 missing, Y has 2..10 -> 8 missing:
    // Better: tip=4 on Y (bodies 2..4 applied to dst); X forks at 1 with heights 2..6 (outworks 4 -> accepted; feed bodies 2,3,4,5 so only 1 missing on X at height 6?
    // Wait: X at height 2..5 has work 5 > 4 -> offer_headers accepted, then feed bodies 2..4 on X -> X has 1 missing body (height 5)!
    // And Y has heights 5..12 (8 missing bodies, heaviest branch!).
    let mut y_blocks = Vec::new();
    let mut y_hdrs = Vec::new();
    for k in 2..=12u64 {
        let blk = mine(&mut src_y, [0x22; 32], GENESIS + 30 * k);
        y_hdrs.push(blk[..codec::HEADER_LEN].to_vec());
        y_blocks.push((k, blk));
    }
    for (k, blk) in &y_blocks {
        if *k <= 4 {
            assert_eq!(dst.offer_block(&None, blk, GENESIS + 30 * k).unwrap().status, "accepted");
        }
    }
    let mut x_blocks = Vec::new();
    let mut x_hdrs = Vec::new();
    for k in 2..=5u64 {
        let blk = mine(&mut src_x, [0x11; 32], GENESIS + 30 * k);
        x_hdrs.push(blk[..codec::HEADER_LEN].to_vec());
        x_blocks.push((k, blk));
    }
    let peer = Some("http://peer.example:8470".to_string());
    let now = GENESIS + 30 * 20;
    dst.peer_connected(&peer, true, now);
    assert_eq!(dst.offer_headers(&peer, &x_hdrs, now).unwrap().status, "accepted");
    // Feed X bodies 2..4 so X has exactly 1 missing body (height 5), while Y has 8 missing bodies (5..12)
    for (k, blk) in &x_blocks {
        if *k <= 4 {
            assert_eq!(dst.offer_block(&peer, blk, now).unwrap().status, "accepted");
        }
    }
    assert_eq!(dst.offer_headers(&peer, &y_hdrs, now).unwrap().status, "accepted");

    let got = dst.wanted_for(&peer, now);
    let x5_id = codec::block_id(&p, &x_hdrs[3]);
    let y_ids: Vec<[u8; 32]> = y_hdrs[3..10].iter().map(|h| codec::block_id(&p, h)).collect();

    let _ = std::fs::remove_dir_all(&d_x);
    let _ = std::fs::remove_dir_all(&d_y);
    let _ = std::fs::remove_dir_all(&d_dst);

    // Phase 1 picks 6 ahead (Y heights 5..=10), phase 2 picks 1 other (X height 5), phase 3 picks 1 more ahead (Y height 11).
    // Returned order MUST keep all 7 ahead bodies contiguous (Y 5..=11) before the 1 other body (X 5).
    assert_eq!(got.len(), 8, "expected full wanted_batch of 8 bodies, got {}", got.len());
    assert_eq!(&got[..7], &y_ids[..], "phase 1 + phase 3 ahead bodies must stay contiguous ahead of other");
    assert_eq!(got[7], x5_id, "weaker-branch body must trail all ahead bodies");
}
