//! Adversarial regressions for pull-sync known-page stalls, trickled-header claim freezes,
//! waiting-list tx push 503 retry + nonce ordering, and push_behind liveness.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::codec::{Send, Tx};
use goose_rules::crypto;
use goose_rules::hash::{address_of, Addr, Hash};
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;

fn params() -> Arc<Params> {
    let tp = vec![
        format!("START_TARGET={START_TARGET}"),
        format!("POW_LIMIT={POW_LIMIT}"),
        "HOLD_BLOCKS=1".to_string(),
    ];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-sync-live-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn open(d: &Path) -> Core {
    Core::open(params(), d, None, &[], U512::ZERO, Limits::default()).unwrap()
}

fn opts(peers: Vec<String>, public: bool, at: u64) -> Options {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    Options {
        host: "127.0.0.1".into(),
        port: 0,
        public,
        peers,
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: false,
        discovery: false,
        start_sync: true,
        clock_offset: at as i64 - now,
    }
}

fn mine_as(c: &mut Core, miner: Addr, now: u64) -> Vec<u8> {
    let t = c.template(miner, &[], now, 0).unwrap();
    let (h, b) = (t.header.unwrap(), t.body.unwrap());
    let mut hdr = h.clone();
    hdr.extend_from_slice(&[0u8; 8]);
    let mut target = [0u8; 32];
    target.copy_from_slice(&hdr[50..82]);
    let mut nonce = 0u64;
    loop {
        hdr[186..194].copy_from_slice(&nonce.to_le_bytes());
        if pow::meets_target(&pow::pow_hash(&c.params, &hdr), &target) {
            break;
        }
        nonce += 1;
    }
    let mut blk = hdr;
    blk.extend_from_slice(&b);
    assert_eq!(c.offer_block(&None, &blk, now).unwrap().status, "accepted");
    blk
}

struct Wallet {
    sk: crypto::SecretKey,
    pk: Vec<u8>,
    addr: Addr,
}

fn wallet(n: u8) -> Wallet {
    let (pk, sk) = crypto::wallet_keys(&[n; 32]);
    let addr = address_of(&pk);
    Wallet { sk, pk, addr }
}

fn send_with_fee(p: &Params, w: &Wallet, to: Addr, amount: u64, fee: u64, nonce: u64) -> (Hash, Vec<u8>) {
    let mut s = Send {
        from: w.addr,
        to,
        amount,
        fee,
        nonce,
        pk: (nonce == 0).then(|| w.pk.clone()),
        sig: Vec::new(),
    };
    let mut msg = p.chain_id().to_vec();
    msg.extend_from_slice(&s.core());
    s.sig = crypto::sign(&w.sk, &msg, &p.ctx_tx, &[9u8; 32]);
    let tx = Tx::Send(s);
    (tx.txid(p), tx.encode())
}

fn read_http(s: &mut std::net::TcpStream) -> (String, String) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end = None;
    let mut content_len = 0usize;
    loop {
        let n = s.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if header_end.is_none() {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
                let head = String::from_utf8_lossy(&buf[..pos]);
                for line in head.lines() {
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
            }
        }
        if let Some(end) = header_end {
            if buf.len() >= end + content_len {
                break;
            }
        }
    }
    let end = header_end.unwrap_or(buf.len());
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let body = String::from_utf8_lossy(&buf[end..buf.len().min(end + content_len)]).to_string();
    (head, body)
}

fn reply_http(s: &mut std::net::TcpStream, code: u16, body: &str) {
    let _ = s.write_all(
        format!(
            "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    );
}

#[test]
fn catch_up_advances_past_full_known_side_branch_page() {
    let (da, db) = (dir("known-page-a"), dir("known-page-b"));
    let mut ca = open(&da);
    let mut cb = open(&db);
    let g0 = ca.g0;
    // 5 shared blocks
    for k in 1..=5 {
        let now = GENESIS + 30 * k;
        let blk = mine_as(&mut ca, [1u8; 32], now);
        assert_eq!(cb.offer_block(&None, &blk, now).unwrap().status, "accepted");
    }
    // 14 blocks on branch A (heights 6..=19), fully known and validated on both ca and cb
    let base = GENESIS + 30 * 5;
    for k in 1..=14 {
        let now = base + 30 * k;
        let blk = mine_as(&mut ca, [0xaa; 32], now);
        assert_eq!(cb.offer_block(&None, &blk, now).unwrap().status, "accepted");
    }
    // Now cb mines a 16-block competing branch B from height 5 (heights 6..=21) so branch A becomes a known side branch.
    // Build branch B on a temporary core and feed it to cb so cb switches cleanly to B.
    let dc = dir("known-page-branch-b");
    let mut cc = open(&dc);
    for k in 1..=5 {
        let bid = ca.id_at(g0 + k).unwrap().unwrap();
        let blk = ca.block(&bid).unwrap().unwrap();
        assert_eq!(cc.offer_block(&None, &blk, GENESIS + 30 * k).unwrap().status, "accepted");
    }
    let mut b_blks = Vec::new();
    for k in 1..=16 {
        let now = base + 30 * k;
        b_blks.push((mine_as(&mut cc, [0xbb; 32], now), now));
    }
    let b_hdrs: Vec<Vec<u8>> = b_blks.iter().map(|(b, _)| b[..goose_rules::codec::HEADER_LEN].to_vec()).collect();
    assert_eq!(cb.offer_headers(&None, &b_hdrs, base + 30 * 16 + 5).unwrap().status, "accepted");
    for (blk, now) in &b_blks {
        assert_eq!(cb.offer_block(&None, blk, *now).unwrap().status, "accepted");
    }
    assert_eq!(cb.tip.height, g0 + 21);

    // Extend branch A on ca by 8 more blocks (heights 20..=27) so A outweighs B.
    for k in 15..=22 {
        let now = base + 30 * k;
        mine_as(&mut ca, [0xaa; 32], now);
    }
    assert!(ca.tip.work > cb.tip.work);
    let (want_h, want_id) = (ca.tip.height, ca.tip.id);
    let at = base + 30 * 22 + 10;

    let a = Node::new(ca, NetLimits::default(), opts(vec![], true, at), None).unwrap();
    a.start();
    let url = format!("http://127.0.0.1:{}", a.port());
    // headers_max = 12 makes page 1 (heights 6..=17) a full page of already-known branch A headers!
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
    assert_eq!((b.tip().height, b.tip().id), (want_h, want_id), "B stalled on full known page");
    assert!(b.in_step());
    b.stop();
    a.stop();
    let _ = std::fs::remove_dir_all(&da);
    let _ = std::fs::remove_dir_all(&db);
    let _ = std::fs::remove_dir_all(&dc);
}

#[test]
fn trickled_headers_with_withheld_bodies_cannot_freeze_in_step() {
    let (da, db) = (dir("trickle-src"), dir("trickle-victim"));
    let mut src = open(&da);
    let g0 = src.g0;
    for k in 1..=90 {
        mine_as(&mut src, [0x33; 32], GENESIS + 30 * k);
    }
    let all_hdrs = src.headers_from(g0 + 1, 90).unwrap();
    let genesis_id = goose_node::hex(&src.id_at(g0).unwrap().unwrap()[..]);
    let p = src.params.clone();
    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&goose_node::net::node::versions_hash(&p));

    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let stop_srv = Arc::new(AtomicBool::new(false));
    let stop_srv2 = stop_srv.clone();
    let _ = l.set_nonblocking(true);
    let srv = std::thread::spawn(move || {
        let mut cursor = 0usize;
        while !stop_srv2.load(Ordering::SeqCst) {
            let Ok((mut s, _)) = l.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            let _ = s.set_nonblocking(false);
            let (head, _) = read_http(&mut s);
            let zero = "00".repeat(32);
            if head.starts_with("GET /p2p/info") {
                let body = format!(
                    "{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"99999\",\"tip\":\"{zero}\",\"work\":\"999999999999999999\",\"time\":\"{}\"}}",
                    GENESIS + 30 * 90
                );
                reply_http(&mut s, 200, &body);
            } else if head.starts_with("POST /p2p/locate") {
                let body = format!("{{\"ok\":true,\"id\":\"{genesis_id}\",\"height\":\"{g0}\"}}");
                reply_http(&mut s, 200, &body);
            } else if head.starts_with("GET /p2p/headers") {
                // Trickle 3 fresh valid headers at a time (each round extends the chain by BEHIND_BLOCKS = 3)
                let end = (cursor + 3).min(all_hdrs.len());
                let slice = &all_hdrs[..end];
                cursor = end;
                let hs: Vec<String> = slice.iter().map(|h| format!("\"{}\"", goose_node::hex(h))).collect();
                reply_http(&mut s, 200, &format!("{{\"ok\":true,\"headers\":[{}]}}", hs.join(",")));
            } else if head.starts_with("GET /p2p/blocks") || head.starts_with("GET /p2p/block") {
                // Withhold every body
                reply_http(&mut s, 404, "{\"ok\":false}");
            } else {
                reply_http(&mut s, 200, "{\"ok\":true,\"txs\":[],\"snapshot\":null}");
            }
        }
    });

    let url = format!("http://127.0.0.1:{port}");
    let lim = NetLimits {
        sync_every: 0.20,
        claim_seconds: 1.2,
        ..NetLimits::default()
    };
    let victim = Node::new(open(&db), lim, opts(vec![url], false, GENESIS + 30 * 90 + 10), None).unwrap();
    victim.start();

    let end = Instant::now() + Duration::from_secs_f64(3.2);
    while !(victim.sync.as_ref().unwrap().claims_spent() && victim.in_step()) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        victim.sync.as_ref().unwrap().claims_spent(),
        "header-only trickle with 404 bodies must exhaust claim_seconds"
    );
    assert!(victim.in_step(), "victim node must recover in_step after claim_seconds expires");

    victim.stop();
    stop_srv.store(true, Ordering::SeqCst);
    let _ = srv.join();
    let _ = std::fs::remove_dir_all(&da);
    let _ = std::fs::remove_dir_all(&db);
}

#[test]
fn waiting_push_retries_after_503_and_orders_nonces_ascending() {
    let d = dir("wait-push");
    let df = dir("wait-push-fork");
    let mut c = open(&d);
    let mut fork = open(&df);
    let alice = wallet(7);
    let bob = wallet(8);
    for k in 1..=2 {
        let blk = mine_as(&mut c, alice.addr, GENESIS + 30 * k);
        assert_eq!(fork.offer_block(&None, &blk, GENESIS + 30 * k).unwrap().status, "accepted");
    }
    let p = c.params.clone();
    let (id0, raw0) = send_with_fee(&p, &alice, bob.addr, 1000, p.min_fee, 0);
    let (id1, raw1) = send_with_fee(&p, &alice, bob.addr, 1000, p.min_fee, 1);
    // Mine nonce 0 on Branch A, then place nonce 1 in waiting; reorging to heavier Branch B rolls
    // nonce 0 back AFTER nonce 1 in insertion order so `waiting_ids` puts nonce 1 ahead of nonce 0!
    assert_eq!(c.offer_tx(&None, &raw0, GENESIS + 90).unwrap().status, "accepted");
    mine_as(&mut c, bob.addr, GENESIS + 90);
    assert_eq!(c.offer_tx(&None, &raw1, GENESIS + 90).unwrap().status, "accepted");
    let f1 = mine_as(&mut fork, bob.addr, GENESIS + 90);
    let f2 = mine_as(&mut fork, bob.addr, GENESIS + 120);
    assert_eq!(
        c.offer_headers(
            &None,
            &[
                f1[..goose_rules::codec::HEADER_LEN].to_vec(),
                f2[..goose_rules::codec::HEADER_LEN].to_vec(),
            ],
            GENESIS + 120,
        )
        .unwrap()
        .status,
        "accepted"
    );
    assert_eq!(c.offer_block(&None, &f1, GENESIS + 120).unwrap().status, "accepted");
    assert_eq!(c.offer_block(&None, &f2, GENESIS + 120).unwrap().status, "accepted");
    let now = GENESIS + 125;
    let ids = c.waiting_ids(10);
    assert_eq!(ids, vec![id1, id0], "reorg must leave nonce-1 ahead of rolled-back nonce-0 in waiting_ids");
    let _ = std::fs::remove_dir_all(&df);

    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&goose_node::net::node::versions_hash(&p));
    let tip_h = c.tip.height;
    let tip_w = c.tip.work.to_decimal();
    let tip_id = goose_node::hex(&c.tip.id);

    let received: Arc<Mutex<Vec<Hash>>> = Arc::new(Mutex::new(Vec::new()));
    let received2 = received.clone();
    let fails_left = Arc::new(AtomicUsize::new(1));
    let fails_left2 = fails_left.clone();
    let stop_srv = Arc::new(AtomicBool::new(false));
    let stop_srv2 = stop_srv.clone();
    let p2 = p.clone();

    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let _ = l.set_nonblocking(true);
    let srv = std::thread::spawn(move || {
        while !stop_srv2.load(Ordering::SeqCst) {
            let Ok((mut s, _)) = l.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            let _ = s.set_nonblocking(false);
            let (head, body) = read_http(&mut s);
            if head.starts_with("GET /p2p/info") {
                let b = format!(
                    "{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"{tip_h}\",\"tip\":\"{tip_id}\",\"work\":\"{tip_w}\",\"time\":\"{now}\"}}"
                );
                reply_http(&mut s, 200, &b);
            } else if head.starts_with("GET /p2p/waiting") {
                reply_http(&mut s, 200, "{\"ok\":true,\"txs\":[],\"snapshot\":null}");
            } else if head.starts_with("POST /p2p/tx") {
                let mut should_fail = false;
                let mut cur = fails_left2.load(Ordering::SeqCst);
                while cur > 0 {
                    match fails_left2.compare_exchange_weak(cur, cur - 1, Ordering::SeqCst, Ordering::SeqCst) {
                        Ok(_) => {
                            should_fail = true;
                            break;
                        }
                        Err(next) => cur = next,
                    }
                }
                if should_fail {
                    reply_http(&mut s, 503, "{\"ok\":false}");
                } else {
                    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                    let raw = goose_rules::codec::from_hex(v["tx"].as_str().unwrap()).unwrap();
                    let tx = goose_rules::offer::decode_tx(&p2, tip_h, &raw).unwrap();
                    received2.lock().unwrap().push(tx.txid(&p2));
                    reply_http(&mut s, 200, "{\"ok\":true,\"status\":\"accepted\"}");
                }
            } else {
                reply_http(&mut s, 200, "{\"ok\":true}");
            }
        }
    });

    let url = format!("http://127.0.0.1:{port}");
    let lim = NetLimits {
        sync_every: 0.05,
        ..NetLimits::default()
    };
    let n = Node::new(c, lim, opts(vec![url], false, now), None).unwrap();
    n.start();

    let end = Instant::now() + Duration::from_secs(10);
    while received.lock().unwrap().len() < 2 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let got = received.lock().unwrap().clone();
    assert_eq!(got, vec![id0, id1], "tx push must survive 503 retry and send nonce-0 before nonce-1");

    n.stop();
    stop_srv.store(true, Ordering::SeqCst);
    let _ = srv.join();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn push_behind_refreshes_heard_during_slow_body_push() {
    let d = dir("push-heard");
    let mut c = open(&d);
    let g0 = c.g0;
    for k in 1..=6 {
        mine_as(&mut c, [0x22; 32], GENESIS + 30 * k);
    }
    let genesis_id = goose_node::hex(&c.id_at(g0).unwrap().unwrap()[..]);
    let p = c.params.clone();
    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&goose_node::net::node::versions_hash(&p));
    let at = GENESIS + 30 * 6 + 5;

    let pushed = Arc::new(AtomicUsize::new(0));
    let pushed2 = pushed.clone();
    let stop_srv = Arc::new(AtomicBool::new(false));
    let stop_srv2 = stop_srv.clone();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let _ = l.set_nonblocking(true);
    let srv = std::thread::spawn(move || {
        while !stop_srv2.load(Ordering::SeqCst) {
            let Ok((mut s, _)) = l.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            let _ = s.set_nonblocking(false);
            let (head, _) = read_http(&mut s);
            if head.starts_with("GET /p2p/info") {
                let b = format!(
                    "{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"{g0}\",\"tip\":\"{genesis_id}\",\"work\":\"0\",\"time\":\"{GENESIS}\"}}"
                );
                reply_http(&mut s, 200, &b);
            } else if head.starts_with("POST /p2p/locate") {
                reply_http(&mut s, 200, &format!("{{\"ok\":true,\"id\":\"{genesis_id}\",\"height\":\"{g0}\"}}"));
            } else if head.starts_with("POST /p2p/headers") {
                reply_http(&mut s, 200, "{\"ok\":true,\"status\":\"accepted\",\"want\":[]}");
            } else if head.starts_with("POST /p2p/block") {
                std::thread::sleep(Duration::from_millis(120));
                pushed2.fetch_add(1, Ordering::SeqCst);
                reply_http(&mut s, 200, "{\"ok\":true,\"status\":\"accepted\"}");
            } else {
                reply_http(&mut s, 200, "{\"ok\":true,\"txs\":[],\"snapshot\":null}");
            }
        }
    });

    let url = format!("http://127.0.0.1:{port}");
    // silence_seconds = 0.40s is SHORTER than 6 * 120ms = 720ms; only n.heard() inside push_behind prevents silence!
    let lim = NetLimits {
        sync_every: 0.05,
        silence_seconds: 0.40,
        ..NetLimits::default()
    };
    let n = Node::new(c, lim, opts(vec![url], false, at), None).unwrap();
    n.start();

    let end = Instant::now() + Duration::from_secs(10);
    while pushed.load(Ordering::SeqCst) < 6 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(pushed.load(Ordering::SeqCst) >= 6, "expected 6 blocks pushed");
    assert!(n.heard_recently(), "node must remain heard_recently while actively pushing blocks");

    n.stop();
    stop_srv.store(true, Ordering::SeqCst);
    let _ = srv.join();
    let _ = std::fs::remove_dir_all(&d);
}
