//! Adversarial regressions for future-hold eviction invariants (supplier ask clearing,
//! connect_children/resume_pending cleanup, bounded `missing`, side byte accounting) and
//! zero-PoW deep-reorg alarm flooding.

use std::path::PathBuf;
use std::sync::Arc;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::codec::{self, Header, HEADER_LEN};
use goose_rules::hash::Hash;
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;

fn params() -> Arc<Params> {
    let tp = vec![
        format!("START_TARGET={START_TARGET}"),
        format!("POW_LIMIT={POW_LIMIT}"),
    ];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-hold-alarm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn open(name: &str, lim: Limits) -> (Core, PathBuf) {
    let d = dir(name);
    let c = Core::open(params(), &d, None, &[], U512::ZERO, lim).unwrap();
    (c, d)
}

fn mine_at(c: &mut Core, miner: u8, now: u64) -> Vec<u8> {
    let t = c.template([miner; 32], &[], now, 0).unwrap();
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

fn make_chain(name: &str, base: &[Vec<u8>], count: usize, miner: u8, step: u64) -> Vec<Vec<u8>> {
    let (mut c, d) = open(name, Limits::default());
    for b in base {
        let h = Header::decode(&b[..HEADER_LEN]).unwrap();
        assert_eq!(c.offer_block(&None, b, h.time).unwrap().status, "accepted");
    }
    let mut t = c.tip.time;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        t += step;
        out.push(mine_at(&mut c, miner, t));
    }
    let _ = std::fs::remove_dir_all(&d);
    out
}

fn block_id(c: &Core, blk: &[u8]) -> Hash {
    codec::block_id(&c.params, &blk[..HEADER_LEN])
}

#[test]
fn hold_eviction_clears_supplier_asked_and_respects_max_missing() {
    let lim = Limits {
        hold_max: 2,
        max_missing: 2,
        ..Limits::default()
    };
    let (mut c, d) = open("hold-asked", lim);
    let peer = Some("http://peer-a:8470".to_string());
    let clock = GENESIS + 300;
    c.peer_connected(&peer, true, clock);

    let b1 = make_chain("ha-1", &[], 1, 0x11, 500).remove(0);
    let b2 = make_chain("ha-2", &[], 1, 0x12, 600).remove(0);
    let b3 = make_chain("ha-3", &[], 1, 0x13, 700).remove(0);
    let id3 = block_id(&c, &b3);

    // Header arrives first; node asks `peer` for b3's body, and `peer` delivers b3 into the hold set.
    assert_eq!(
        c.offer_headers(&peer, &[b3[..HEADER_LEN].to_vec()], clock).unwrap().status,
        "accepted"
    );
    assert!(c.wanted_for(&peer, clock).contains(&id3));
    c.asked(&peer, &id3, clock);
    assert_eq!(c.offer_block(&peer, &b3, clock).unwrap().status, "held");
    assert_eq!(c.offer_block(&peer, &b2, clock).unwrap().status, "held");

    // b1 (nearer timestamp) evicts b3 from hold back into `missing`.
    assert_eq!(c.offer_block(&peer, &b1, clock).unwrap().status, "held");
    assert!(!c.held.contains(&id3));
    assert!(c.missing.contains_key(&id3), "evicted b3 must re-enter missing");
    assert!(c.missing.len() <= 2, "missing must stay within max_missing");

    // Supplier `peer` must NOT be permanently disqualified by a stale `asked[id3] = (None, 0)` entry!
    let want = c.wanted_for(&peer, clock + 1);
    assert!(
        want.contains(&id3),
        "supplier peer must still be eligible to re-fetch evicted held block b3"
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn hold_eviction_via_connect_children_drops_body_and_tracks_missing() {
    let lim = Limits {
        hold_max: 1,
        ..Limits::default()
    };
    let (mut c, d) = open("hold-child", lim);
    // Parent + child: parent at GENESIS+300 (connectable at clock=GENESIS+300), child at GENESIS+900 (future-held!)
    let parent = make_chain("hc-p", &[], 1, 0x21, 300).remove(0);
    let child = make_chain("hc-c", std::slice::from_ref(&parent), 1, 0x21, 600).remove(0);
    // Earlier future block at GENESIS+1100 (further ahead than child's GENESIS+900)
    let far = make_chain("hc-far", &[], 1, 0x22, 1100).remove(0);
    let id_far = block_id(&c, &far);
    let id_child = block_id(&c, &child);
    let clock = GENESIS + 300;

    // Put `far` (GENESIS+1100) into the 1-slot hold set at clock = GENESIS+300.
    assert_eq!(c.offer_block(&None, &far, clock).unwrap().status, "held");
    assert!(c.held.contains(&id_far));

    // Deliver parent + child headers, then child body at clock = GENESIS+800 (within FUTURE_LIMIT of
    // child's GENESIS+900!) BEFORE parent body -> enters pending_parent.
    assert_eq!(
        c.offer_headers(&None, &[parent[..HEADER_LEN].to_vec(), child[..HEADER_LEN].to_vec()], GENESIS + 800)
            .unwrap()
            .status,
        "accepted"
    );
    assert_eq!(c.offer_block(&None, &child, GENESIS + 800).unwrap().status, "pending_parent");

    // Now deliver parent body at clock = GENESIS+300: connect_children sees child (GENESIS+900) > clock+120,
    // moves child into the 1-slot hold set, and evicts `far` (GENESIS+1100)!
    assert_eq!(c.offer_block(&None, &parent, clock).unwrap().status, "accepted");
    assert!(c.held.contains(&id_child), "nearer child must occupy hold slot");
    assert!(!c.held.contains(&id_far), "further-ahead far block must be evicted");
    // Verify SQLite `bodies` table directly (Core::block returns None for any non-VALID header)
    let bodies_left: i64 = rusqlite::Connection::open(d.join("goosenode.sqlite3"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM bodies WHERE id = ?1", [&id_far[..]], |r| r.get(0))
        .unwrap();
    assert_eq!(bodies_left, 0, "evicted far block body must be dropped from SQLite bodies table");
    assert!(c.missing.contains_key(&id_far), "evicted far block must re-enter missing");

    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn zero_pow_deep_fork_spam_cannot_flood_or_evict_alarms() {
    let main = make_chain("zpow-m", &[], 30, 0x11, 30);
    let real_fork = make_chain("zpow-f", &main[..10], 25, 0x22, 30);
    let lim = Limits {
        reorg_limit: 10,
        ..Limits::default()
    };
    let (mut c, d) = open("zpow-c", lim);
    let late = GENESIS + 30 * 60;
    for b in &main {
        assert_eq!(c.offer_block(&None, b, late).unwrap().status, "accepted");
    }

    // 1. Single zero-PoW garbage headers referencing 10 different old blocks (heights 1..=10)
    for h_idx in 0..10 {
        let mut fake = real_fork[0][..HEADER_LEN].to_vec();
        // Point prev at main[h_idx] and set height = h_idx + 2, invalid PoW nonce
        let parent_id = block_id(&c, &main[h_idx]);
        let mut hdr = Header::decode(&fake).unwrap();
        hdr.prev = parent_id;
        hdr.height = (h_idx as u64) + 2;
        hdr.nonce ^= 0xdead_beef_cafe_babe;
        fake = hdr.encode().to_vec();
        let r = c.offer_headers(&None, &[fake], late).unwrap();
        assert_eq!(r.status, "refused_deep");
    }
    assert!(
        c.alarms().is_empty(),
        "single zero-PoW garbage headers must not create reorg alarms: {:?}",
        c.alarms()
    );

    // 2. Full 25-header unmined deep fork (claiming > tip.work, but hs[0] has invalid PoW)
    let mut bad_fork: Vec<Vec<u8>> = real_fork.iter().map(|b| b[..HEADER_LEN].to_vec()).collect();
    let mut h0 = Header::decode(&bad_fork[0]).unwrap();
    let mut target = [0u8; 32];
    target.copy_from_slice(&bad_fork[0][50..82]);
    // Find a nonce that definitely FAILS PoW
    loop {
        h0.nonce = h0.nonce.wrapping_add(1);
        let enc = h0.encode();
        if !pow::meets_target(&pow::pow_hash(&c.params, &enc), &target) {
            bad_fork[0] = enc.to_vec();
            break;
        }
    }
    // Re-link bad_fork[1..] to bad_fork[0] so linkage passes while PoW on bad_fork[0] fails
    let mut prev = codec::block_id(&c.params, &bad_fork[0]);
    for hb in bad_fork.iter_mut().skip(1) {
        let mut h = Header::decode(hb).unwrap();
        h.prev = prev;
        *hb = h.encode().to_vec();
        prev = codec::block_id(&c.params, hb);
    }
    let r = c.offer_headers(&None, &bad_fork, late).unwrap();
    assert_eq!((r.status, r.code.as_deref()), ("refused_deep", Some("REORG_LIMIT")));
    assert!(
        c.alarms().is_empty(),
        "unmined deep fork with invalid PoW on first header must not raise a reorg alarm"
    );

    // 2b. One real mined header (hs[0] valid PoW) + 24 fabricated zero-PoW descendants (hs[1] invalid PoW)
    // must ALSO raise zero reorg alarms!
    let mut one_pow_fork: Vec<Vec<u8>> = real_fork.iter().map(|b| b[..HEADER_LEN].to_vec()).collect();
    let mut h1 = Header::decode(&one_pow_fork[1]).unwrap();
    let mut target1 = [0u8; 32];
    target1.copy_from_slice(&one_pow_fork[1][50..82]);
    loop {
        h1.nonce = h1.nonce.wrapping_add(1);
        let enc = h1.encode();
        if !pow::meets_target(&pow::pow_hash(&c.params, &enc), &target1) {
            one_pow_fork[1] = enc.to_vec();
            break;
        }
    }
    let mut prev1 = codec::block_id(&c.params, &one_pow_fork[1]);
    for hb in one_pow_fork.iter_mut().skip(2) {
        let mut h = Header::decode(hb).unwrap();
        h.prev = prev1;
        *hb = h.encode().to_vec();
        prev1 = codec::block_id(&c.params, hb);
    }
    let r = c.offer_headers(&None, &one_pow_fork, late).unwrap();
    assert_eq!((r.status, r.code.as_deref()), ("refused_deep", Some("REORG_LIMIT")));
    assert!(
        c.alarms().is_empty(),
        "single mined header plus fabricated descendants must not raise a reorg alarm"
    );

    // 3. A genuine mined deep fork DOES raise the reorg alarm.
    let good_hdrs: Vec<Vec<u8>> = real_fork.iter().map(|b| b[..HEADER_LEN].to_vec()).collect();
    let r = c.offer_headers(&None, &good_hdrs, late).unwrap();
    assert_eq!((r.status, r.code.as_deref()), ("refused_deep", Some("REORG_LIMIT")));
    assert!(
        c.alarms().iter().any(|a| a.kind == "reorg"),
        "genuine mined deep fork must raise a reorg alarm"
    );

    let _ = std::fs::remove_dir_all(&d);
}
