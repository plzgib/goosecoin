//! Adversarial regressions for pool session peer-binding (cross-peer ban prevention),
//! pool readiness gating on `in_step()` (not `heard_recently()`), and preserving
//! `addr_last` uptime accounting when `store.add_share` fails.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::mine::pool::{signin_context, signin_message, Pool, Work};
use goose_node::mine::PoolLimits;
use goose_node::net::limits::NetLimits;
use goose_node::net::mining;
use goose_node::net::node::{Node, Options};
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::crypto;
use goose_rules::hash::{address_of, Addr};
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;
const T0: u64 = GENESIS + 30;
const NAME: &str = "pool.adversarial";
const OPERATOR: Addr = [0x55; 32];

fn params() -> Arc<Params> {
    let tp = vec![
        format!("START_TARGET={START_TARGET}"),
        format!("POW_LIMIT={POW_LIMIT}"),
    ];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-pool-adv-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sign_hello(p: &Params, seed: u8, expiry: u64) -> (Addr, Vec<u8>, Vec<u8>) {
    let (pk, sk) = crypto::wallet_keys(&[seed; 32]);
    let addr = address_of(&pk);
    let sig = crypto::sign(&sk, &signin_message(p, NAME, expiry), &signin_context(p), &[9u8; 32]);
    (addr, pk, sig)
}

fn find_nonce(p: &Params, w: &Work, want_block: bool, good_share: bool) -> u64 {
    let mut hdr = w.header.clone();
    for nonce in 0..200_000u64 {
        hdr[186..194].copy_from_slice(&nonce.to_le_bytes());
        let h = pow::pow_hash(p, &hdr);
        let is_share = h[..] <= w.share_target[..];
        let is_block = h[..] <= w.target[..];
        if good_share && is_share && (want_block == is_block) {
            return nonce;
        }
        if !good_share && !is_share {
            return nonce;
        }
    }
    panic!("no matching nonce found");
}

#[test]
fn cross_peer_session_use_is_refused_and_cannot_ban_victim() {
    let d = dir("peer-bind");
    let p = params();
    let mut core = Core::open(p.clone(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let lim = PoolLimits {
        bad_shares: 3,
        ..PoolLimits::default()
    };
    let mut pool = Pool::open(p.clone(), OPERATOR, &d.join("pool"), NAME, lim, Some(1000)).unwrap();

    // Victim signs in from peer 10.0.0.1
    let (addr, pk, sig) = sign_hello(&p, 1, T0 + 3600);
    let sid = pool
        .hello(&mut core, addr, &pk, T0 + 3600, &sig, "10.0.0.1", T0, true)
        .unwrap()
        .unwrap()
        .session;
    let work = pool
        .work_for_peer(&mut core, &sid, "10.0.0.1", T0, true)
        .unwrap()
        .unwrap();

    // Attacker at peer 10.0.0.2 obtains the session id and tries work, report lookup, and bad shares.
    match pool.work_for_peer(&mut core, &sid, "10.0.0.2", T0, true).unwrap() {
        Err(e) => assert_eq!(e.word, "no_session"),
        Ok(_) => panic!("attacker work_for_peer must be rejected"),
    }
    assert!(
        pool.who_is_for_peer(&sid, "10.0.0.2", T0).is_none(),
        "report lookup must reject mismatched peer"
    );
    for k in 0..5u64 {
        let bad_nonce = find_nonce(&p, &work, false, false) + k;
        match pool
            .share_begin_for_peer(&mut core, &sid, "10.0.0.2", &work.job, bad_nonce, T0, true)
            .unwrap()
        {
            Err(e) => assert_eq!(e.word, "no_session", "attacker share must fail before hashing or banning"),
            Ok(_) => panic!("attacker share_begin_for_peer must be rejected"),
        }
    }

    // Victim's session is still alive and victim is NOT banned.
    assert!(pool.who_is_for_peer(&sid, "10.0.0.1", T0).is_some());
    assert!(pool.work_for_peer(&mut core, &sid, "10.0.0.1", T0, true).unwrap().is_ok());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn pool_refuses_work_and_block_offer_while_behind_peers() {
    let d = dir("behind-peers");
    let p = params();
    let core = Core::open(p.clone(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let now_wall = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: true,
        peers: vec!["http://127.0.0.1:9".into()],
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: false,
        discovery: false,
        start_sync: false,
        clock_offset: T0 as i64 - now_wall,
    };
    let node = Node::new(core, NetLimits::default(), opts, Some(&d)).unwrap();
    node.serve_pool(OPERATOR, &d.join("pool"), NAME).unwrap();
    node.start();

    // Node has heard recently from peer, AND peer claims a chain 100 blocks ahead:
    // heard_recently() == true, but in_step() == false!
    node.heard();
    let mono = node.peers.mono();
    node.peers.with("http://127.0.0.1:9", |pi| {
        pi.last_ok = Some(mono);
        pi.claim = Some((100, U512::from_u64(u64::MAX)));
    });
    assert!(node.heard_recently());
    assert!(!node.in_step());

    let (addr, pk, sig) = sign_hello(&p, 2, T0 + 3600);
    let mut hello_args = serde_json::Map::new();
    hello_args.insert("addr".into(), serde_json::json!(goose_node::hex(&addr)));
    hello_args.insert("pk".into(), serde_json::json!(goose_node::hex(&pk)));
    hello_args.insert("expiry".into(), serde_json::json!((T0 + 3600).to_string()));
    hello_args.insert("sig".into(), serde_json::json!(goose_node::hex(&sig)));
    let (_, h_ans) = mining::pool_hello(&node, &hello_args, "127.0.0.1:50000").unwrap();
    let sid = h_ans["session"].as_str().unwrap().to_string();

    // Asking for work while behind peers MUST fail with not_ready!
    let err = mining::pool_work(&node, sid.clone(), "127.0.0.1:50000").unwrap_err();
    assert_eq!(err.error, "not_ready", "pool must refuse work when behind peers");

    // Once peer claim clears (node is in step), work succeeds.
    node.peers.with("http://127.0.0.1:9", |pi| {
        pi.claim = Some((0, U512::ZERO));
    });
    assert!(node.in_step());
    let (_, w_ans) = mining::pool_work(&node, sid.clone(), "127.0.0.1:50000").unwrap();
    let job = w_ans["job"].as_str().unwrap().to_string();
    let w = Work {
        job: job.clone(),
        header: goose_rules::codec::from_hex(w_ans["header"].as_str().unwrap()).unwrap(),
        target: goose_rules::codec::from_hex(w_ans["target"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap(),
        share_target: goose_rules::codec::from_hex(w_ans["share_target"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap(),
        height: 1,
    };
    let winning_nonce = find_nonce(&p, &w, true, true);

    // Before the winning share arrives, peer jumps ahead again so node is no longer in step.
    node.peers.with("http://127.0.0.1:9", |pi| {
        pi.claim = Some((100, U512::from_u64(u64::MAX)));
    });
    assert!(!node.in_step());

    // Share may be counted, but the stale winning block MUST NOT be offered while !in_step()!
    let (_, s_ans) = mining::pool_share(&node, sid, "127.0.0.1:50000", job, winning_nonce).unwrap();
    assert_eq!(s_ans["block"], serde_json::Value::Bool(false), "stale block must not be offered behind peers");
    assert_eq!(node.tip().height, 0);

    // Independently verify the post-hash transition: share_begin succeeds while heard=true,
    // then set_heard(false) runs before share_end — winning block must NOT be offered!
    let d2 = dir("behind-posthash");
    let mut core2 = Core::open(p.clone(), &d2.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut pool2 = Pool::open(p.clone(), OPERATOR, &d2.join("pool"), NAME, PoolLimits::default(), Some(1000)).unwrap();
    let sid2 = pool2
        .hello(&mut core2, addr, &pk, T0 + 3600, &sig, "10.0.0.9", T0, true)
        .unwrap()
        .unwrap()
        .session;
    let w2 = pool2.work(&mut core2, &sid2, T0, true).unwrap().unwrap();
    let win2 = find_nonce(&p, &w2, true, true);
    let pending = pool2
        .share_begin(&mut core2, &sid2, &w2.job, win2, T0, true)
        .unwrap()
        .unwrap();
    let mut hdr2 = w2.header.clone();
    hdr2[186..194].copy_from_slice(&win2.to_le_bytes());
    let h2 = pow::pow_hash(&p, &hdr2);
    // Node falls behind peers AFTER share_begin and hashing, right before share_end:
    pool2.set_heard(false);
    assert!(!pool2.share_end(&mut core2, pending, h2, T0).unwrap().unwrap());
    assert_eq!(core2.tip.height, 0, "post-hash set_heard(false) must block stale winning block");
    let _ = std::fs::remove_dir_all(&d2);

    node.stop();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn failed_add_share_does_not_overwrite_addr_last() {
    let d = dir("addr-last");
    let p = params();
    let mut core = Core::open(p.clone(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let pool_dir: PathBuf = d.join("pool");
    let mut pool = Pool::open(p.clone(), OPERATOR, &pool_dir, NAME, PoolLimits::default(), Some(1000)).unwrap();

    let (addr, pk, sig) = sign_hello(&p, 3, T0 + 3600);
    let sid = pool
        .hello(&mut core, addr, &pk, T0 + 3600, &sig, "10.0.0.3", T0, true)
        .unwrap()
        .unwrap()
        .session;
    let w = pool.work(&mut core, &sid, T0, true).unwrap().unwrap();
    let n1 = find_nonce(&p, &w, false, true);
    assert!(!pool.share(&mut core, &sid, &w.job, n1, T0, true).unwrap().unwrap());

    // Hold a write lock on pool.sqlite3 so the share at T0 + 50 fails `store.add_share` with SQLITE_BUSY!
    let db_path: &Path = &pool_dir.join("pool.sqlite3");
    let blocker = rusqlite::Connection::open(db_path).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE;").unwrap();

    let mut hdr = w.header.clone();
    let mut n2 = n1 + 1;
    loop {
        hdr[186..194].copy_from_slice(&n2.to_le_bytes());
        let h = pow::pow_hash(&p, &hdr);
        if h[..] <= w.share_target[..] && h[..] > w.target[..] {
            break;
        }
        n2 += 1;
    }
    let res = pool.share(&mut core, &sid, &w.job, n2, T0 + 50, true).unwrap();
    assert_eq!(res.unwrap_err().word, "busy", "locked pool DB must return busy");

    // Release the lock and retry the same share at T0 + 60: active_seconds MUST reflect the full 60s gap
    // from T0 (NOT 10s from the failed attempt at T0 + 50!).
    blocker.execute_batch("ROLLBACK;").unwrap();
    drop(blocker);

    assert!(!pool.share(&mut core, &sid, &w.job, n2, T0 + 60, true).unwrap().unwrap());
    let active: i64 = rusqlite::Connection::open(db_path)
        .unwrap()
        .query_row("SELECT SUM(active) FROM miner_days", [], |r| r.get(0))
        .unwrap();
    assert_eq!(active, 60, "failed add_share must not have overwritten addr_last");

    let _ = std::fs::remove_dir_all(&d);
}
