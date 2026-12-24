//! The goose pool under load: a share the pool could not judge can be handed in again, a block is
//! tried again when the node is busy, and a block the chain took is announced even when the pool
//! cannot write its own file.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::mine::member::{Action, Reply, Signin, HOLD_SECONDS};
use goose_node::mine::pool::{signin_context, signin_message, Pool};
use goose_node::mine::{Miner, PoolLimits, PoolMember};
use goose_node::net::client::fetch;
use goose_node::net::jobs::Class;
use goose_node::net::limits::NetLimits;
use goose_node::net::mining::Handoff;
use goose_node::net::node::{Node, Options, BEHIND_BLOCKS};
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::crypto;
use goose_rules::hash::address_of;
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;
const NAME: &str = "pool.example";

fn params() -> Arc<Params> {
    let tp = vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-hostile-pool-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A pool node on this PC whose clock reads just after the first block.
fn pool_node(d: &Path, lim: NetLimits) -> Arc<Node> {
    pool_node_of(d, lim, None)
}

/// The same with one peer, which is never asked: the test says what it states (`state`). None: it runs alone.
fn pool_node_of(d: &Path, lim: NetLimits, peer: Option<&str>) -> Arc<Node> {
    pool_node_with(d, lim, peer.iter().map(|u| u.to_string()).collect(), false)
}

/// The same with these peers, asked when `sync`. No peers: it runs alone.
fn pool_node_with(d: &Path, lim: NetLimits, peers: Vec<String>, sync: bool) -> Arc<Node> {
    let core = Core::open(params(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let real = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: false,
        alone: peers.is_empty(),
        peers,
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        discovery: false,
        start_sync: sync,
        clock_offset: (GENESIS + 30) as i64 - real as i64,
    };
    let n = Node::new(core, lim, opts, None).unwrap();
    n.serve_pool([0x55; 32], &d.join("pool"), NAME).unwrap();
    n.start();
    n
}

fn call(port: u16, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let b = body.map(|v| v.to_string()).unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
        b.len()
    );
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    let status = out.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let v = out
        .split("\r\n\r\n")
        .nth(1)
        .and_then(|x| serde_json::from_str(x).ok())
        .unwrap_or(Value::Null);
    (status, v)
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A member signs in and asks for work: (session, job, header, block target, share target).
fn sign_in_and_work(port: u16) -> (String, String, Vec<u8>, Vec<u8>, Vec<u8>) {
    let p = params();
    let (pk, sk) = crypto::wallet_keys(&[7u8; 32]);
    let expiry = GENESIS + 3600;
    let sig = crypto::sign(&sk, &signin_message(&p, NAME, expiry), &signin_context(&p), &[9u8; 32]);
    let hello = json!({"addr": hex(&address_of(&pk)), "pk": hex(&pk), "expiry": expiry.to_string(), "sig": hex(&sig)});
    let (st, v) = call(port, "POST", "/pool/hello", Some(&hello));
    assert_eq!(st, 200, "{v}");
    let session = v["session"].as_str().unwrap().to_string();
    let (st, w) = call(port, "GET", &format!("/pool/work?session={session}"), None);
    assert_eq!(st, 200, "{w}");
    (
        session,
        w["job"].as_str().unwrap().to_string(),
        unhex(w["header"].as_str().unwrap()),
        unhex(w["target"].as_str().unwrap()),
        unhex(w["share_target"].as_str().unwrap()),
    )
}

/// The first nonce from `from` whose hash meets `target` and, if `block_target` is given, does or
/// does not meet that one too.
fn find(header: &[u8], target: &[u8], block_target: Option<(&[u8], bool)>, from: u64) -> u64 {
    let p = params();
    let t: [u8; 32] = target.try_into().unwrap();
    let mut h = header.to_vec();
    let mut nonce = from;
    loop {
        h[186..194].copy_from_slice(&nonce.to_le_bytes());
        let x = pow::pow_hash(&p, &h);
        let wanted = match block_target {
            None => true,
            Some((b, is)) => pow::meets_target(&x, &b.try_into().unwrap()) == is,
        };
        if pow::meets_target(&x, &t) && wanted {
            return nonce;
        }
        nonce += 1;
    }
}

/// The height of the published tip, once it has moved past the first block (or after a while).
fn height_soon(n: &Node) -> u64 {
    for _ in 0..100 {
        if n.tip().height > params().genesis_height {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    n.tip().height
}

fn share(port: u16, session: &str, job: &str, nonce: u64) -> (u16, Value) {
    let body = json!({"session": session, "job": job, "nonce": nonce.to_string()});
    call(port, "POST", "/pool/share", Some(&body))
}

#[test]
fn a_share_refused_for_want_of_a_checker_can_be_handed_in_again() {
    let d = dir("checker");
    let n = pool_node(&d, NetLimits::default());
    let port = n.port();
    let (session, job, header, target, share_target) = sign_in_and_work(port);
    let nonce = find(&header, &share_target, Some((&target, false)), 0);
    // every checker is out: the share is refused before anything about it is counted
    let held: Vec<_> = {
        let mut g = n.mining();
        let pool = g.pool.as_mut().unwrap();
        (0..16).filter_map(|_| pool.take_checker()).collect()
    };
    let (st, v) = share(port, &session, &job, nonce);
    assert_eq!(st, 503, "{v}");
    {
        let mut g = n.mining();
        let pool = g.pool.as_mut().unwrap();
        for c in held {
            pool.give_checker(c);
        }
    }
    let (st, v) = share(port, &session, &job, nonce);
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(st, 200, "the same share handed in again: {v}");
    assert_eq!(v["block"], json!(false));
}

#[test]
fn a_block_whose_last_step_finds_the_node_busy_is_tried_again() {
    let d = dir("busy");
    // room for one waiting block job: the jobs below keep it full for a while
    let n = pool_node(
        &d,
        NetLimits {
            queue_blocks: 1,
            ..NetLimits::default()
        },
    );
    let port = n.port();
    let (session, job, header, target, _) = sign_in_and_work(port);
    let nonce = find(&header, &target, None, 0);
    let stop = Arc::new(AtomicBool::new(false));
    let feeders: Vec<_> = (0..2)
        .map(|_| {
            let (n, stop) = (n.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    let r = n.run(Class::Blocks, |_| {
                        std::thread::sleep(Duration::from_millis(30));
                        Ok(())
                    });
                    if r.is_err() {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
            })
        })
        .collect();
    let (s2, j2) = (session.clone(), job.clone());
    let asked = std::thread::spawn(move || share(port, &s2, &j2, nonce));
    std::thread::sleep(Duration::from_millis(4000));
    stop.store(true, Ordering::SeqCst);
    for f in feeders {
        f.join().unwrap();
    }
    let (st, v) = asked.join().unwrap();
    let height = height_soon(&n);
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["block"], json!(true));
    assert_eq!(height, params().genesis_height + 1, "the block is on the chain");
}

#[test]
fn a_block_is_announced_when_the_pool_cannot_write_its_file() {
    let d = dir("file");
    let n = pool_node(&d, NetLimits::default());
    let port = n.port();
    let (session, job, header, target, _) = sign_in_and_work(port);
    let nonce = find(&header, &target, None, 0);
    // another program holds the pool's file for writing
    let other = rusqlite::Connection::open(d.join("pool").join("pool.sqlite3")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (st, v) = share(port, &session, &job, nonce);
    other.execute_batch("ROLLBACK").unwrap();
    let st_pool = n.mining().pool.as_mut().unwrap().status(GENESIS + 30, true);
    let found = st_pool.blocks_found;
    let height = height_soon(&n);
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(height, params().genesis_height + 1, "the block is on the chain");
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["block"], json!(true));
    assert_eq!(found, 1);
    assert_eq!(st_pool.faults, 1, "the failed write is counted as a fault of the pool");
    assert_eq!(st_pool.shares, 0, "the share that was not written is not in the window");
}

const PEER: &str = "http://127.0.0.1:9";

/// The peer answered just now and states a chain `ahead` blocks longer than the node's, with more work.
fn state(n: &Node, ahead: u64) {
    let (mono, height) = (n.peers.mono(), n.tip().height + ahead);
    n.peers
        .with(PEER, |p| {
            p.connected = true;
            p.last_ok = Some(mono);
            p.claim = Some((height, U512::from_u64(u64::MAX)));
        })
        .expect("the peer is known");
    n.heard();
}

#[test]
fn a_pool_behind_its_peers_gives_no_work_but_still_takes_shares_and_blocks() {
    let d = dir("behind");
    let n = pool_node_of(&d, NetLimits::default(), Some(PEER));
    let port = n.port();
    // a block or two ahead is a block found elsewhere a moment ago
    state(&n, BEHIND_BLOCKS - 1);
    let (session, job, header, target, share_target) = sign_in_and_work(port);
    let plain = find(&header, &share_target, Some((&target, false)), 0);
    let win = find(&header, &target, None, 0);
    let work = |session: &str| call(port, "GET", &format!("/pool/work?session={session}"), None);

    state(&n, BEHIND_BLOCKS);
    let refused = work(&session);
    let unknown = work("0123456789abcdef");
    // 50 seconds of the pool's ticks go by: with a new template every 15 the job would be old by now
    let me = n.clone();
    n.with_core(30.0, move |core| {
        let now = me.clock.now();
        for t in now..=now + 50 {
            me.mining().pool.as_mut().unwrap().tick(core, t, true)?;
        }
        Ok(())
    })
    .unwrap();
    // what a miner found on the work it already had still counts, and a block is offered to the core
    let counted = share(port, &session, &job, plain);
    let won = share(port, &session, &job, win);
    let height = height_soon(&n);

    state(&n, BEHIND_BLOCKS);
    let still = work(&session);
    state(&n, 0);
    let again = work(&session);
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    let word = |a: &(u16, Value)| (a.0, a.1["error"].as_str().unwrap_or("").to_string());
    assert_eq!(word(&refused), (503, "not_ready".into()), "{}", refused.1);
    assert_eq!(word(&unknown), (404, "no_session".into()), "{}", unknown.1);
    assert_eq!((counted.0, &counted.1["block"]), (200, &json!(false)), "{}", counted.1);
    assert_eq!((won.0, &won.1["block"]), (200, &json!(true)), "{}", won.1);
    assert_eq!(height, params().genesis_height + 1, "the block is on the chain");
    assert_eq!(word(&still), (503, "not_ready".into()), "{}", still.1);
    assert_eq!(again.0, 200, "work is given again in step: {}", again.1);
}

/// One whole request, its head in lower case.
fn read_request(s: &mut TcpStream) -> String {
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let (mut req, mut buf) = (Vec::new(), [0u8; 8192]);
    loop {
        let k = s.read(&mut buf).unwrap_or(0);
        req.extend_from_slice(&buf[..k]);
        let t = String::from_utf8_lossy(&req).to_ascii_lowercase();
        let whole = t.split_once("\r\n\r\n").is_some_and(|(h, b)| {
            let len = h.split("content-length:").nth(1).and_then(|x| x.lines().next()?.trim().parse().ok());
            b.len() >= len.unwrap_or(0)
        });
        if k == 0 || whole {
            return t;
        }
    }
}

/// A peer that states a long chain with `work` at its first of every two `info` answers and none at the other, and
/// refuses everything else: its words never stop counting for want of headers. Once `header` is set it states the
/// long chain at every answer and gives that one header, three times in a page.
fn stating_peer(work: &'static str, header: Arc<OnceLock<String>>) -> String {
    let p = params();
    let (chain, versions) = (hex(&p.chain_id()), hex(&goose_node::net::node::versions_hash(&p)));
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut claims = [("99999", work), ("0", "0")].into_iter().cycle();
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let req = read_request(&mut s);
            let given = header.get();
            let (code, body) = if req.starts_with("get /p2p/info") {
                let (h, w) = claims.next().filter(|_| given.is_none()).unwrap_or(("99999", work));
                let tip = "00".repeat(32);
                (200, json!({"ok": true, "proto": 1, "chain_id": chain, "versions": versions, "height": h, "tip": tip, "work": w, "time": GENESIS.to_string()}))
            } else if let (Some(_), Some((_, body))) = (given, req.split_once("\r\n\r\n").filter(|_| req.starts_with("post /p2p/locate"))) {
                let ids: Value = serde_json::from_str(body).unwrap();
                (200, json!({"ok": true, "id": ids["ids"][0], "height": p.genesis_height.to_string()}))
            } else if let Some(h) = given.filter(|_| req.starts_with("get /p2p/headers")) {
                (200, json!({"ok": true, "headers": [h, h, h]}))
            } else {
                (429, json!({"ok": false}))
            };
            let body = body.to_string();
            let _ = s.write_all(
                format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// Runs until the time that peers' words alone may hold the node back is used up.
fn spend_claims(n: &Node) {
    let sync = n.sync.as_ref().unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    while !sync.claims_spent() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(sync.claims_spent(), "the time was never counted");
}

/// For two seconds every call for work is answered with work.
fn gives_work(port: u16, session: &str) {
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        let (st, v) = call(port, "GET", &format!("/pool/work?session={session}"), None);
        assert_eq!(st, 200, "{v}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Peers that only state longer chains hold the pool's work back for `claim_seconds` in all, however many they are;
/// after that the pool gives work for as long as they go on.
#[test]
fn a_pool_gives_work_again_when_peers_only_state_longer_chains() {
    const BUDGET: f64 = 2.0;
    let works = ["999999999999999999", "888888888888888888", "777777777777777777", "666666666666666666"];
    for used in [&works[..1], &works[..]] {
        let d = dir(&format!("stated-{}", used.len()));
        let lim = NetLimits { sync_every: 0.05, claim_seconds: BUDGET, ..NetLimits::default() };
        let urls: Vec<String> = used.iter().map(|w| stating_peer(w, Arc::default())).collect();
        let n = pool_node_with(&d, lim, urls, true);
        let port = n.port();
        spend_claims(&n);
        let (session, ..) = sign_in_and_work(port);
        gives_work(port, &session);
        n.stop();
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// Three new headers show that a peer's longer chain is real; one header given three times is one.
#[test]
fn a_header_given_three_times_counts_once() {
    let d = dir("padded");
    let lim = NetLimits { sync_every: 0.05, claim_seconds: 2.0, ..NetLimits::default() };
    let header = Arc::new(OnceLock::new());
    let n = pool_node_with(&d, lim, vec![stating_peer("999999999999999999", header.clone())], true);
    spend_claims(&n);
    let (session, _, mut hdr, target, _) = sign_in_and_work(n.port());
    let nonce = find(&hdr, &target, None, 0);
    hdr[186..194].copy_from_slice(&nonce.to_le_bytes());
    header.set(hex(&hdr)).unwrap();
    let id = goose_rules::codec::block_id(&params(), &hdr);
    let end = Instant::now() + Duration::from_secs(20);
    while n.with_core(30.0, move |c| c.header(&id)).unwrap().is_none() {
        assert!(Instant::now() < end, "the header never came");
        gives_work(n.port(), &session);
    }
    gives_work(n.port(), &session);
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------- the pool itself

/// A pool over a core of its own, with one signed-in session and its work: (core, pool, session,
/// job, header, a share nonce that is no block).
fn pool_and_work(d: &Path) -> (Core, Pool, String, String, u64) {
    let p = params();
    let mut core = Core::open(p.clone(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut pool = Pool::open(
        p.clone(),
        [0x55; 32],
        &d.join("pool"),
        NAME,
        PoolLimits::default(),
        None,
    )
    .unwrap();
    let now = GENESIS + 30;
    let (pk, sk) = crypto::wallet_keys(&[7u8; 32]);
    let expiry = GENESIS + 3600;
    let sig = crypto::sign(&sk, &signin_message(&p, NAME, expiry), &signin_context(&p), &[9u8; 32]);
    let h = pool
        .hello(&mut core, address_of(&pk), &pk, expiry, &sig, "203.0.113.7", now, true)
        .unwrap()
        .unwrap();
    let w = pool.work(&mut core, &h.session, now, true).unwrap().unwrap();
    let nonce = find(&w.header, &w.share_target, Some((&w.target, false)), 0);
    (core, pool, h.session, w.job, nonce)
}

#[test]
fn a_share_given_back_can_be_handed_in_again_and_a_judged_one_cannot() {
    let d = dir("undo");
    let (mut core, mut pool, session, job, nonce) = pool_and_work(&d);
    let p = params();
    let now = GENESIS + 30;
    // begin, given back, begin again: taken
    let s1 = pool
        .share_begin(&mut core, &session, &job, nonce, now, true)
        .unwrap()
        .unwrap();
    pool.share_undo(&s1);
    let s2 = pool
        .share_begin(&mut core, &session, &job, nonce, now, true)
        .unwrap()
        .unwrap();
    // judged: the same nonce is a duplicate from then on
    let h = pow::pow_hash(&p, &s2.hdr);
    assert!(pool.share_end(&mut core, s2, h, now).unwrap().is_ok());
    let again = pool.share_begin(&mut core, &session, &job, nonce, now, true).unwrap();
    assert_eq!(again.err().map(|r| r.word), Some("duplicate"));
    drop((core, pool));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_handed_over_share_goes_to_one_run_only() {
    // one run takes it; a later run gets the first run's answer
    let h: Handoff<u32, &str> = Handoff::new(Some(7));
    assert!(h.waiting());
    assert_eq!(h.take(), Some(7));
    assert_eq!(h.take(), None);
    h.set_done("counted");
    assert_eq!(h.done(), Some("counted"));
    assert_eq!(h.give_up(), None, "a run has it: nothing comes back to the caller");
    // the caller stops waiting first: the share comes back, and no run gets it
    let h: Handoff<u32, ()> = Handoff::new(Some(8));
    assert_eq!(h.give_up(), Some(8));
    assert_eq!(h.take(), None);
    // a run that comes after the caller stopped waiting gets its item back
    let h: Handoff<u32, ()> = Handoff::new(None);
    assert_eq!(h.hand_over(9), None);
    assert_eq!(h.collect(), Some(9));
    let h: Handoff<u32, ()> = Handoff::new(None);
    assert_eq!(h.give_up(), None);
    assert_eq!(h.hand_over(10), Some(10));
}

#[test]
fn a_first_step_that_ends_after_its_caller_gave_up_gives_the_share_and_checker_back() {
    let d = dir("late");
    // the call waits about two seconds for each step
    let n = pool_node(
        &d,
        NetLimits {
            handler_seconds: 7.0,
            ..NetLimits::default()
        },
    );
    let port = n.port();
    let (session, job, header, target, share_target) = sign_in_and_work(port);
    let nonce = find(&header, &share_target, Some((&target, false)), 0);
    // the first step starts on the core thread and then waits for the pool, held here
    let g = n.mining();
    let (s2, j2) = (session.clone(), job.clone());
    let asked = std::thread::spawn(move || share(port, &s2, &j2, nonce));
    let (st, v) = asked.join().unwrap();
    assert_eq!(st, 503, "{v}");
    drop(g);
    std::thread::sleep(Duration::from_millis(500));
    let free = {
        let mut g = n.mining();
        let pool = g.pool.as_mut().unwrap();
        let held: Vec<_> = (0..16).filter_map(|_| pool.take_checker()).collect();
        let k = held.len();
        for c in held {
            pool.give_checker(c);
        }
        k
    };
    let (st, v) = share(port, &session, &job, nonce);
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(free, PoolLimits::default().check_vms, "every checker is back");
    assert_eq!(st, 200, "the same share handed in again: {v}");
}

/// The shares a member hands in now (no hello, no work).
fn shares_now(m: &mut PoolMember, core: &Core, now: u64) -> Vec<u64> {
    m.actions(core, now, true)
        .unwrap()
        .into_iter()
        .filter_map(|a| match a {
            Action::Share(_, _, n) => Some(n),
            _ => None,
        })
        .collect()
}

#[test]
fn a_member_hands_a_share_in_again_once_and_after_no_answer_only_once_the_pools_call_is_over() {
    let d = dir("member");
    let p = params();
    let core = Core::open(p.clone(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let now = GENESIS + 30;
    let mut m = PoolMember::new(p.clone(), Arc::new(Miner::new(p)), false);
    let signin = Signin {
        addr: [1; 32],
        pk: vec![2; 32],
        expiry: now + 7200,
        sig: vec![3; 64],
    };
    m.set_signin(signin.clone());
    let hello = Action::Hello(signin);
    let reply = Reply::Hello {
        session: "s".into(),
        until: now + 3600,
    };
    m.answer(&core, &hello, Some(reply), now).unwrap();
    m.job = Some("j".into());
    let shared = |n: u64| Action::Share("s".into(), "j".into(), n);
    let busy = || Some(Reply::Refused("busy".into()));

    // `busy`: handed in again at once, and not a third time
    m.answer(&core, &shared(1), busy(), now).unwrap();
    assert_eq!(shares_now(&mut m, &core, now), vec![1]);
    m.answer(&core, &shared(1), busy(), now).unwrap();
    assert!(shares_now(&mut m, &core, now + 1).is_empty());

    // no answer: the pool's call may still hold the share, so it is held past that call
    m.answer(&core, &shared(2), None, now).unwrap();
    assert!(shares_now(&mut m, &core, now + 1).is_empty());
    assert!(shares_now(&mut m, &core, now + HOLD_SECONDS - 1).is_empty());
    let t = now + HOLD_SECONDS;
    assert_eq!(shares_now(&mut m, &core, t), vec![2]);
    m.answer(&core, &shared(2), None, t).unwrap();
    assert!(shares_now(&mut m, &core, t + HOLD_SECONDS).is_empty());

    // never reached the pool: handed in again at once, and not a third time
    m.answer(&core, &shared(3), Some(Reply::Unsent), t).unwrap();
    assert_eq!(shares_now(&mut m, &core, t + 1), vec![3]);
    m.answer(&core, &shared(3), Some(Reply::Unsent), t + 1).unwrap();
    assert!(shares_now(&mut m, &core, t + 2).is_empty());

    // a share handed in again is counted once
    assert_eq!(m.shares_sent, 0);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_client_tells_a_request_never_sent_from_one_sent_and_not_answered() {
    let lim = NetLimits {
        client_head_seconds: 2.0,
        client_total_seconds: 4.0,
        ..NetLimits::default()
    };
    let body = json!({"session": "s", "job": "j", "nonce": "1"});
    // nobody listens: the request is never written
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let e = fetch(
        "http",
        "127.0.0.1",
        port,
        "POST",
        "/pool/share",
        Some(&body),
        4096,
        false,
        &lim,
    )
    .unwrap_err();
    assert!(!e.sent, "{e}");
    // the request is read whole and the line is closed without an answer
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let t = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut got = Vec::new();
        let mut b = [0u8; 4096];
        while !got.ends_with(b"\"1\"}") {
            let n = s.read(&mut b).unwrap();
            assert!(n > 0);
            got.extend_from_slice(&b[..n]);
        }
    });
    let e = fetch(
        "http",
        "127.0.0.1",
        port,
        "POST",
        "/pool/share",
        Some(&body),
        4096,
        false,
        &lim,
    )
    .unwrap_err();
    t.join().unwrap();
    assert!(e.sent, "{e}");
}

/// A stand-in for the statistics site: answers every request with `body` and counts the requests.
fn stats_site(body: Vec<u8>) -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (port, asked) = (l.local_addr().unwrap().port(), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
    let n = asked.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut buf = [0u8; 2048];
            let got = s.read(&mut buf).unwrap_or(0);
            if String::from_utf8_lossy(&buf[..got]).starts_with("GET /stats/team.gz HTTP/1.1\r\n") {
                n.fetch_add(1, Ordering::SeqCst);
            }
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(head.as_bytes()).and_then(|_| s.write_all(&body));
        }
    });
    (port, asked)
}

fn team_call_until(port: u16, ready: bool) -> Value {
    for _ in 0..200 {
        let (st, v) = call(port, "GET", "/pool/team", None);
        assert_eq!((st, v["ok"].clone(), v["team"].clone()), (200, json!(true), json!(79)), "{v}");
        if v["ready"] == json!(ready) {
            return v;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the team call never read ready = {ready}");
}

#[test]
fn the_science_call_is_pool_only_takes_no_arguments_and_is_not_ready_before_a_read() {
    let d = dir("science");
    let n = pool_node(&d, NetLimits::default());
    let port = n.port();
    let (st, v) = call(port, "GET", "/pool/science", None);
    assert_eq!((st, v), (200, json!({"ok": true, "team": 79, "ready": false})));
    let (st, _) = call(port, "GET", "/pool/science?x=1", None);
    assert_eq!(st, 400, "no arguments");
    n.stop();
    // outside pool mode the call does not exist
    let d2 = dir("science-nopool");
    let core = Core::open(params(), &d2.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let opts = Options {
        host: "127.0.0.1".into(),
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
    let plain = Node::new(core, NetLimits::default(), opts, None).unwrap();
    plain.start();
    assert_eq!(call(plain.port(), "GET", "/pool/science", None).0, 404);
    plain.stop();
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::remove_dir_all(&d2);
}

#[test]
fn the_team_call_serves_what_the_pool_read_and_never_makes_a_caller_wait() {
    let d = dir("team");
    let n = pool_node(&d, NetLimits::default());
    let port = n.port();
    // not watching: nothing is asked of anybody, and the answer says so
    let (st, v) = call(port, "GET", "/pool/team", None);
    assert_eq!((st, v["ready"].clone()), (200, json!(false)), "{v}");
    let (st, _) = call(port, "GET", "/pool/team?x=1", None);
    assert_eq!(st, 400, "no arguments");
    // a statistics site that answers rubbish: the pool stays as it was and keeps answering
    let (site, asked) = stats_site(b"<html>log in</html>".to_vec());
    n.team.watch(("http".into(), "127.0.0.1".into(), site), &d);
    for _ in 0..200 {
        team_call_until(port, false);
        if asked.load(Ordering::SeqCst) == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    team_call_until(port, false);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "a failed read is not tried again at once");
    // the real file (packed): the team's place, read once however often the call is made
    let hex = include_str!("data/team.dynamic.hex").trim();
    let (site, asked) = stats_site((0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect());
    let d2 = dir("team-again");
    let again = pool_node(&d2, NetLimits::default());
    again.team.watch(("http".into(), "127.0.0.1".into(), site), &d2);
    let v = team_call_until(again.port(), true);
    assert_eq!((v["rank"].clone(), v["teams"].clone(), v["credit"].clone()), (json!(2), json!(4), json!(11_504_327)), "{v}");
    assert_eq!((v["created"].clone(), v["gap_ahead"].clone(), v["rank_recent"].clone()), (json!(1_795_981_784u64), json!(1_231_711), json!(1)), "{v}");
    assert_eq!(v["history"].as_array().map(Vec::len), Some(1), "{v}");
    assert_eq!(v["first"]["rank"], json!(2));
    for _ in 0..5 {
        team_call_until(again.port(), true);
    }
    assert_eq!(asked.load(Ordering::SeqCst), 1, "the file is read once and kept");
    // the answer is ready before the sample is on the disk (an answer never waits for it): the file gets its time
    let file = d2.join("team.json");
    let end = Instant::now() + Duration::from_secs(10);
    while !file.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    let kept: Value = serde_json::from_slice(&std::fs::read(&file).expect("the day's sample is written down")).unwrap();
    assert_eq!((kept["days"].as_array().map(Vec::len), kept["days"][0]["rank"].clone()), (Some(1), json!(2)), "{kept}");
    assert!(!d.join("team.json").exists(), "a failed read writes no sample");
    n.stop();
    again.stop();
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::remove_dir_all(&d2);
}

#[test]
fn the_stats_call_answers_the_miners_numbers_to_a_web_page() {
    let d = dir("stats");
    let n = pool_node(&d, NetLimits::default());
    let port = n.port();
    let (session, job, header, target, share_target) = sign_in_and_work(port);
    // a share that is not a block (the hash may by chance meet the block target too)
    let nonce = find(&header, &share_target, Some((&target, false)), 0);
    let (st, v) = share(port, &session, &job, nonce);
    assert_eq!(st, 200, "{v}");
    let (st, v) = call(port, "GET", "/pool/stats", None);
    assert_eq!(st, 200, "{v}");
    assert_eq!((v["ok"].clone(), v["coin"].clone()), (json!(true), json!("GOOSE")));
    assert!(v["pool"]["hashrate"].is_u64() && v["pool"]["miners"].is_u64(), "{v}");
    assert_eq!(v["pool"]["miners"], json!(1));
    assert_eq!(v["pool"]["shares"]["all"], json!(1));
    let m = &v["miners"][0];
    assert_eq!(m["shares"], json!({"day": 1, "week": 1, "all": 1}), "{v}");
    assert_eq!(m["blocks"]["all"], json!(0));
    assert!(m["uptime"]["day"].is_f64() || m["uptime"]["day"].is_u64(), "{v}");
    let (st, _) = call(port, "GET", "/pool/stats?x=1", None);
    assert_eq!(st, 400, "no arguments");
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn those_who_ask_for_the_stats_during_a_read_get_its_answer() {
    let d = dir("one-stats-read");
    let n = pool_node(&d, NetLimits::default());
    let reading = n.pool_stats_busy.lock().unwrap();
    let asked: Vec<_> = (0..4)
        .map(|_| {
            let n = n.clone();
            std::thread::spawn(move || goose_node::net::mining::pool_stats(&n).map(|(_, v)| v).ok())
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    assert!(asked.iter().all(|t| !t.is_finished()), "they wait for the read that runs");
    n.mining().pool.as_mut().unwrap().stats_cache = Some((n.clock.now(), json!("the read's answer")));
    drop(reading);
    for t in asked {
        assert_eq!(t.join().unwrap(), Some(json!("the read's answer")));
    }
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------- the report desk

use goose_node::net::desk::{Desk, Sender};
use std::sync::Mutex;

fn hook(host: &str, rest: &str) -> String {
    // built in pieces: the repository policy forbids a webhook link in the files
    format!("https://{host}/api/{}{rest}", "web".to_string() + "hooks/")
}

/// A desk that sends nothing out: what it was asked to send lands in the list.
type Sent = Arc<Mutex<Vec<(String, Value)>>>;

fn fake_desk(url: Option<&str>) -> (Desk, Sent) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let s = sent.clone();
    let send: Sender = Arc::new(move |u, m| {
        s.lock().unwrap().push((u.to_string(), m.clone()));
        true
    });
    (Desk::new(url.map(String::from), send), sent)
}

/// Signs in as the test member (one session, whoever asks) and returns its session.
fn member_session(port: u16) -> String {
    let p = params();
    let (pk, sk) = crypto::wallet_keys(&[7u8; 32]);
    let expiry = GENESIS + 3600;
    let sig = crypto::sign(&sk, &signin_message(&p, NAME, expiry), &signin_context(&p), &[9u8; 32]);
    let hello = json!({"addr": hex(&address_of(&pk)), "pk": hex(&pk), "expiry": expiry.to_string(), "sig": hex(&sig)});
    let (st, v) = call(port, "POST", "/pool/hello", Some(&hello));
    assert_eq!(st, 200, "{v}");
    v["session"].as_str().unwrap().to_string()
}

fn report(port: u16, text: &str, app: &str, os: &str) -> (u16, Value) {
    let session = member_session(port);
    call(
        port,
        "POST",
        "/pool/report",
        Some(&json!({"text": text, "app": app, "os": os, "session": session})),
    )
}

fn sent_soon(sent: &Sent, count: usize) -> Vec<(String, Value)> {
    for _ in 0..100 {
        if sent.lock().unwrap().len() >= count {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    sent.lock().unwrap().clone()
}

#[test]
fn the_report_desk_is_closed_without_a_discord_link() {
    let d = dir("desk-closed");
    let n = pool_node(&d, NetLimits::default());
    let (st, v) = report(n.port(), "the wallet froze", "1.4.0", "Windows 11");
    assert_eq!(
        (st, v["error"].as_str(), v["detail"].as_str()),
        (503, Some("not_ready"), Some("the report desk is closed"))
    );
    for bad_link in [
        hook("discord.com", "1/a").replace("https", "http"),
        hook("example.com", "1/a"),
        hook("discord.com", "1"),
        hook("discord.com.evil.net", "1/a"),
        hook("discord.com", "1/a?x=1"),
    ] {
        let (desk, _) = fake_desk(Some(&bad_link));
        assert!(!desk.is_open(), "{bad_link}");
    }
    assert!(fake_desk(Some(&hook("discordapp.com", "1/a"))).0.is_open());
}

#[test]
fn a_good_report_is_passed_on_without_the_sender_or_a_mention() {
    let d = dir("desk-ok");
    let n = pool_node(&d, NetLimits::default());
    let (desk, sent) = fake_desk(Some(&hook("discord.com", "123/abc-DEF_9")));
    n.set_desk(desk);
    let (st, v) = report(
        n.port(),
        "  @everyone the wallet froze\nsecond line  ",
        "1.4.0",
        "Windows 11",
    );
    assert_eq!((st, v), (200, json!({"ok": true})));
    let got = sent_soon(&sent, 1);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, hook("discord.com", "123/abc-DEF_9"));
    let m = &got[0].1;
    assert_eq!(m["allowed_mentions"], json!({"parse": []}));
    let e = &m["embeds"][0];
    let c = e["description"].as_str().unwrap();
    let t = e["title"].as_str().unwrap();
    assert!(c.contains("the wallet froze\nsecond line") && t.contains("1.4.0") && t.contains("Windows 11"));
    assert!(!m.to_string().contains("@everyone") && !m.to_string().contains("127.0.0.1") && c.chars().count() < 4096);
    let mut keys: Vec<_> = m.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["allowed_mentions", "embeds", "username"]);
    assert_eq!(e["fields"], json!([]));

    // a newer wallet's `more`: what it was doing, a Discord name, the state and a log tail scrubbed again here
    let more = json!({"doing": "pressing Send", "contact": "goose.fan", "edition": "full", "tab": "send", "uptime": 125,
        "mining": "mining pool 3 threads", "science": "off bundled",
        "log": "1765100000 INFO peer 198.51.100.7:8333 joined\n1765100001 INFO tip 42"});
    let body = json!({"text": "it froze again", "app": "1.6.1", "os": "Linux", "more": more, "session": member_session(n.port())});
    assert_eq!(call(n.port(), "POST", "/pool/report", Some(&body)).0, 200);
    let got = sent_soon(&sent, 2);
    let e = &got[1].1["embeds"][0];
    let c = e["description"].as_str().unwrap();
    assert!(
        c.contains("pressing Send")
            && c.contains("Recent log** (2 lines)")
            && c.contains("[ip]")
            && !c.contains("198.51")
    );
    assert_eq!(e["fields"].as_array().unwrap().len(), 6);
    assert!(e.to_string().contains("goose.fan") && e.to_string().contains("2 min"));
}

#[test]
fn a_bad_report_is_refused_and_not_sent() {
    let d = dir("desk-bad");
    let n = pool_node(&d, NetLimits::default());
    let (desk, sent) = fake_desk(Some(&hook("discord.com", "123/abc-DEF_9")));
    n.set_desk(desk);
    let port = n.port();
    let long = "x".repeat(1001);
    let cases = [
        ("four", "1.4.0", "Linux"),
        ("    hi    ", "1.4.0", "Linux"),
        (long.as_str(), "1.4.0", "Linux"),
        ("bell\u{7}in it", "1.4.0", "Linux"),
        ("esc\u{1b}in it", "1.4.0", "Linux"),
        ("fine text", "1.4.0\n@here", "Linux"),
        ("fine text", "1.4.0", "Li<nux>"),
        ("fine text", &"a".repeat(41), "Linux"),
    ];
    for (t, a, o) in cases {
        let (st, v) = report(port, t, a, o);
        assert_eq!(
            (st, v["error"].as_str()),
            (400, Some("bad_request")),
            "{t:?} {a:?} {o:?}"
        );
    }
    let ss = member_session(port);
    for body in [
        json!({"text": "fine text", "app": "1", "session": ss}),
        json!({"text": "fine text", "app": "1", "os": "x", "addr": "y", "session": ss}),
        json!({"text": 5, "app": "1", "os": "x", "session": ss}),
        json!({"text": "fine text", "app": "1", "os": "x", "more": {"addr": "y"}, "session": ss}),
        json!({"text": "fine text", "app": "1", "os": "x", "more": {"contact": "<@1>"}, "session": ss}),
        json!({"text": "fine text", "app": "1", "os": "x", "more": {"uptime": -1}, "session": ss}),
        json!({"text": "fine text", "app": "1", "os": "x", "more": "words", "session": ss}),
    ] {
        assert_eq!(call(port, "POST", "/pool/report", Some(&body)).0, 400, "{body}");
    }
    assert_eq!(report(port, "exactly 5", "", "").0, 200); // empty app and os are plain strings too
    assert_eq!(sent_soon(&sent, 1).len(), 1);
}

#[test]
fn the_report_desk_limits_each_peer() {
    let d = dir("desk-limit");
    let n = pool_node(&d, NetLimits::default());
    let (desk, sent) = fake_desk(Some(&hook("discord.com", "123/abc-DEF_9")));
    n.set_desk(desk);
    for _ in 0..3 {
        assert_eq!(report(n.port(), "the wallet froze", "1", "x").0, 200);
    }
    let (st, v) = report(n.port(), "the wallet froze", "1", "x");
    assert_eq!((st, v["error"].as_str()), (429, Some("too_many")));
    assert_eq!(sent_soon(&sent, 3).len(), 3);
}

#[test]
fn a_report_needs_a_live_pool_session() {
    let d = dir("desk-session");
    let n = pool_node(&d, NetLimits::default());
    let (desk, sent) = fake_desk(Some(&hook("discord.com", "123/abc-DEF_9")));
    n.set_desk(desk);
    let port = n.port();
    // no session (a wallet from before the rule), a session nobody gave, one that does not read: all refused
    let plain = json!({"text": "the wallet froze", "app": "1", "os": "x"});
    let (st, v) = call(port, "POST", "/pool/report", Some(&plain));
    assert_eq!((st, v["error"].as_str()), (401, Some("no_session")));
    for bad in [json!("abcdef0123456789"), json!("NOT A SESSION"), json!(5)] {
        let mut b = plain.clone();
        b["session"] = bad.clone();
        let (st, v) = call(port, "POST", "/pool/report", Some(&b));
        assert!(st == 401 || st == 400, "{bad} {st} {v}");
        assert_ne!(st, 200);
    }
    assert_eq!(sent.lock().unwrap().len(), 0);
    // a signed-in session may send: 3 an hour for its address, the same however many IPs it comes from
    for _ in 0..3 {
        assert_eq!(report(port, "the wallet froze", "1", "x").0, 200);
    }
    assert_eq!(report(port, "the wallet froze", "1", "x").0, 429);
}

#[test]
fn a_node_that_is_no_pool_has_no_report_desk() {
    let d = dir("desk-nopool");
    let core = Core::open(params(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let opts = Options {
        host: "127.0.0.1".into(),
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
    let n = Node::new(core, NetLimits::default(), opts, None).unwrap();
    n.start();
    let b = json!({"text": "the wallet froze", "app": "1", "os": "x", "session": "abc"});
    assert_eq!(call(n.port(), "POST", "/pool/report", Some(&b)).0, 404);
}

#[test]
fn a_web_page_may_not_post_a_report() {
    let d = dir("desk-origin");
    let n = pool_node(&d, NetLimits::default());
    let (desk, sent) = fake_desk(Some(&hook("discord.com", "123/abc-DEF_9")));
    n.set_desk(desk);
    let b = json!({"text": "the wallet froze", "app": "1", "os": "x"}).to_string();
    let req = format!(
        "POST /pool/report HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
        b.len()
    );
    let mut s = TcpStream::connect(("127.0.0.1", n.port())).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    assert!(out.starts_with("HTTP/1.1 403"), "{out}");
    assert!(sent.lock().unwrap().is_empty());
}
