//! Header and snapshot offers under load: the bound on headers without a body keeps the chain
//! being fetched, and offers that cost the core work without costing points still cost their
//! sender something.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::testnet::test_values;
use goose_node::Id;
use goose_rules::bigint::U512;
use goose_rules::codec::{self, Header, Snapshot, SIG_LEN};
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
    let d = std::env::temp_dir().join(format!("goose-hostile-sync-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(dir: &Path, lim: Limits) -> Core {
    Core::open(params(), dir, None, &[], U512::ZERO, lim).unwrap()
}

/// Mines one block on the tip at clock `now` for `miner` and gives it to the core.
fn mine(core: &mut Core, miner: [u8; 32], now: u64) -> Vec<u8> {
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
    blk
}

/// The headers of `n` blocks mined on the first block, 30 seconds apart.
fn chain(name: &str, miner: [u8; 32], n: u64) -> Vec<Vec<u8>> {
    let d = dir(name);
    let mut c = open(&d, Limits::default());
    let g0 = c.g0;
    for k in 1..=n {
        mine(&mut c, miner, GENESIS + 30 * k);
    }
    let hs = c.headers_from(g0 + 1, n).unwrap();
    drop(c);
    let _ = std::fs::remove_dir_all(&d);
    hs
}

fn id_of(p: &Params, hb: &[u8]) -> Id {
    codec::block_id(p, hb)
}

fn stored(c: &Core, hs: &[Vec<u8>]) -> usize {
    let p = c.params.clone();
    hs.iter()
        .filter(|h| c.status(&id_of(&p, h)).unwrap() != "unknown")
        .count()
}

const PEER: &str = "in:203.0.113.7";

#[test]
fn headers_over_the_missing_bound_never_forget_the_chain_being_fetched() {
    let hs = chain("bound-src", [0x11; 32], 60);
    let d = dir("bound");
    let mut b = open(
        &d,
        Limits {
            max_missing: 50,
            ..Limits::default()
        },
    );
    let now = GENESIS + 30 * 61;
    let peer = Some(PEER.to_string());
    let r = b.offer_headers(&peer, &hs[..40], now).unwrap();
    assert_eq!(r.status, "accepted");
    assert_eq!(stored(&b, &hs[..40]), 40);
    let r = b.offer_headers(&peer, &hs[..60], now).unwrap();
    let kept = stored(&b, &hs);
    // the headers taken before are all still there, the bound holds, and `accepted` means all kept
    assert_eq!(stored(&b, &hs[..40]), 40, "status {} kept {kept}", r.status);
    assert!(b.missing.len() <= 50, "missing {}", b.missing.len());
    assert_eq!(kept, 50);
    assert_eq!(r.status, "limited", "not every header was kept");
    assert_eq!(r.penalty, 0);
    drop(b);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_weaker_branch_gives_up_its_far_end_first() {
    let a = chain("far-a", [0x11; 32], 40);
    let bb = chain("far-b", [0x22; 32], 45);
    let d = dir("far");
    let mut c = open(
        &d,
        Limits {
            max_missing: 50,
            ..Limits::default()
        },
    );
    let now = GENESIS + 30 * 46;
    let peer = Some(PEER.to_string());
    assert_eq!(c.offer_headers(&peer, &a, now).unwrap().status, "accepted");
    let r = c.offer_headers(&peer, &bb, now).unwrap();
    assert_eq!(r.status, "accepted");
    assert_eq!(stored(&c, &bb), 45, "the stronger branch is kept whole");
    assert_eq!(stored(&c, &a[..5]), 5, "the weaker branch keeps its start");
    assert_eq!(stored(&c, &a[5..]), 0);
    assert!(c.missing.len() <= 50);
    drop(c);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_block_offered_whole_is_taken_while_the_bound_is_full() {
    let ahead = chain("whole-src", [0x22; 32], 50);
    let d = dir("whole");
    let mut c = open(
        &d,
        Limits {
            max_missing: 50,
            ..Limits::default()
        },
    );
    let peer = Some(PEER.to_string());
    let now = GENESIS + 30 * 51;
    assert_eq!(c.offer_headers(&peer, &ahead, now).unwrap().status, "accepted");
    assert_eq!(c.missing.len(), 50);
    // a block of this node's own, with its body: taken, and the headers that wait stay
    mine(&mut c, [0x11; 32], GENESIS + 30);
    assert_eq!(stored(&c, &ahead), 50);
    assert_eq!(c.missing.len(), 50);
    drop(c);
    let _ = std::fs::remove_dir_all(&d);
}

/// A header of the next version on the first block, whose proof of work fails, from `nonce` on.
fn newer_version_header(c: &mut Core, now: u64, nonce: u64) -> Vec<u8> {
    let p = c.params.clone();
    let t = c.template([0x11; 32], &[], now, 0).unwrap();
    let mut raw = t.header.unwrap();
    raw.extend_from_slice(&[0u8; 8]);
    let mut h = Header::decode(&raw).unwrap();
    h.version = p.version_at(h.height).unwrap() as u16 + 1;
    h.nonce = nonce;
    let mut target = [0u8; 32];
    target.copy_from_slice(&raw[50..82]);
    loop {
        let hb = h.encode().to_vec();
        if !pow::meets_target(&pow::pow_hash(&p, &hb), &target) {
            return hb;
        }
        h.nonce += 1;
    }
}

#[test]
fn a_newer_version_header_with_a_wrong_proof_of_work_is_hashed_once_and_costs_no_points() {
    let d = dir("version");
    let mut c = open(&d, Limits::default());
    let p = c.params.clone();
    let now = GENESIS + 30;
    let hb = newer_version_header(&mut c, now, 0);
    // a header built on it, so that offering both runs the version probe again
    let mut child = Header::decode(&hb).unwrap();
    child.prev = id_of(&p, &hb);
    child.height += 1;
    child.time += 30;
    let run = [hb.clone(), child.encode().to_vec()];
    let peer = Some(PEER.to_string());
    let r = c.offer_headers(&peer, std::slice::from_ref(&hb), now).unwrap();
    assert_eq!(
        (r.status, r.code.as_deref(), r.penalty),
        ("invalid_header", Some("E_VERSION"), 0)
    );
    assert!(r.costly, "its proof of work was computed and failed");
    // offered again, alone or with a header on it: answered from memory, nothing hashed
    for offer in [std::slice::from_ref(&hb), &run[..]] {
        let r = c.offer_headers(&peer, offer, now).unwrap();
        assert_eq!((r.status, r.penalty), ("invalid_header", 0));
        assert!(!r.costly, "hashed again");
    }
    drop(c);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_branch_held_without_bodies_does_not_lock_out_a_heavier_one() {
    let a = chain("lock-a", [0x11; 32], 50);
    let b = chain("lock-b", [0x22; 32], 60);
    let d = dir("lock");
    let mut c = open(
        &d,
        Limits {
            max_missing: 50,
            ..Limits::default()
        },
    );
    let now = GENESIS + 30 * 61;
    let peer = Some(PEER.to_string());
    assert_eq!(c.offer_headers(&peer, &a, now).unwrap().status, "accepted");
    // the heavier branch comes 30 headers at a time, as a peer's batches would
    c.offer_headers(&peer, &b[..30], now).unwrap();
    let first = stored(&c, &b[..30]);
    assert!(first >= 20, "{first} of the first 30 kept");
    c.offer_headers(&peer, &b[30..], now).unwrap();
    // the next round asks again from the first header it lacks
    let k = stored(&c, &b);
    c.offer_headers(&peer, &b[k..], now).unwrap();
    let (kept_b, kept_a) = (stored(&c, &b), stored(&c, &a));
    assert!(c.missing.len() <= 50);
    assert_eq!(
        stored(&c, &b[..kept_b]),
        kept_b,
        "the heavier branch is kept from its start"
    );
    assert!(kept_b >= 45 && kept_b > kept_a, "b {kept_b}, a {kept_a}");
    drop(c);
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------- over HTTP

/// A public node whose clock reads `at`.
fn public_node(core: Core, at: u64) -> Arc<Node> {
    let real = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let opts = Options {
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
        clock_offset: at as i64 - real as i64,
    };
    let n = Node::new(core, NetLimits::default(), opts, None).unwrap();
    n.start();
    n
}

/// One POST of a JSON body; the HTTP status and the whole answer.
fn post(port: u16, path: &str, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    (out.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), out)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn a_sender_of_dropped_header_runs_is_slowed_down() {
    let d = dir("dropped");
    let mut c = open(&d, Limits::default());
    let p = c.params.clone();
    let g0 = c.g0;
    for k in 1..=300 {
        mine(&mut c, [0x11; 32], GENESIS + 30 * k);
    }
    let real = c.headers_from(g0 + 1, 300).unwrap();
    // the same times and targets from another miner: as much work as the tip, so `dropped`
    let mut prev = Header::decode(&real[0]).unwrap().prev;
    let mut fake = Vec::new();
    for hb in &real {
        let mut h = Header::decode(hb).unwrap();
        h.miner = [0x22; 32];
        h.prev = prev;
        let e = h.encode().to_vec();
        prev = id_of(&p, &e);
        fake.push(e);
    }
    let n = public_node(c, GENESIS + 30 * 301);
    let body = format!(
        "{{\"headers\":[{}]}}",
        fake.iter()
            .map(|h| format!("\"{}\"", hex(h)))
            .collect::<Vec<_>>()
            .join(",")
    );
    let answers: Vec<(u16, String)> = (0..6).map(|_| post(n.port(), "/p2p/headers", &body)).collect();
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    assert!(answers[0].1.contains("\"dropped\""), "{}", answers[0].1);
    let codes: Vec<u16> = answers.iter().map(|a| a.0).collect();
    assert!(codes.contains(&429), "{codes:?}");
}

#[test]
fn a_sender_of_newer_version_headers_with_wrong_proofs_is_slowed_down() {
    let d = dir("version-http");
    let mut c = open(&d, Limits::default());
    let now = GENESIS + 30;
    let mut hs = Vec::new();
    let mut from = 0;
    for _ in 0..4 {
        let hb = newer_version_header(&mut c, now, from);
        from = Header::decode(&hb).unwrap().nonce + 1;
        hs.push(hb);
    }
    let n = public_node(c, now);
    let answers: Vec<(u16, String)> = hs
        .iter()
        .map(|h| post(n.port(), "/p2p/headers", &format!("{{\"headers\":[\"{}\"]}}", hex(h))))
        .collect();
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    assert!(answers[0].1.contains("E_VERSION"), "{}", answers[0].1);
    let codes: Vec<u16> = answers.iter().map(|a| a.0).collect();
    assert_eq!(codes[0], 200);
    assert!(codes.contains(&429), "{codes:?}");
}

#[test]
fn a_sender_of_snapshots_refused_without_points_is_slowed_down() {
    let d = dir("snapshot");
    let c = open(&d, Limits::default());
    let g0 = c.g0;
    let n = public_node(c, GENESIS + 30);
    // a snapshot that reads as one but is refused for what the node's state says (no points)
    let snap = Snapshot {
        ver: 1,
        kind: 1,
        project: 1,
        export_time: GENESIS + 10,
        base_height: g0,
        file_hash: [0x33; 32],
        confirms: vec![],
        entries: vec![],
        signers: 1,
        sigs: vec![vec![0x44; SIG_LEN]],
    };
    let body = format!("{{\"snapshot\":\"{}\"}}", hex(&snap.encode()));
    let answers: Vec<(u16, String)> = (0..8).map(|_| post(n.port(), "/p2p/snapshot", &body)).collect();
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    assert!(answers[0].1.contains("\"rejected\""), "{}", answers[0].1);
    let codes: Vec<u16> = answers.iter().map(|a| a.0).collect();
    assert!(codes.contains(&429), "{codes:?}");
}

#[test]
fn withheld_headers_on_a_weaker_branch_cannot_starve_a_heavier_branch_in_wanted() {
    let weak = chain("starve-weak", [0x11; 32], 30);
    let heavy = chain("starve-heavy", [0x22; 32], 35);
    let d = dir("starve-heavy-wins");
    let mut c = open(
        &d,
        Limits {
            wanted_scan: 20,
            wanted_batch: 10,
            ..Limits::default()
        },
    );
    let p = c.params.clone();
    let now = GENESIS + 30 * 40;
    let peer_a = Some("http://peer-a.test".to_string());
    let peer_b = Some("http://peer-b.test".to_string());
    c.peer_connected(&peer_a, true, now);
    c.peer_connected(&peer_b, true, now);

    // Peer A inserts 30 (> wanted_scan=20) withheld headers first; honest Peer B inserts 35 heavier headers after.
    assert_eq!(c.offer_headers(&peer_a, &weak, now).unwrap().status, "accepted");
    assert_eq!(c.offer_headers(&peer_b, &heavy, now).unwrap().status, "accepted");

    let want_ahead: Vec<Id> = heavy[..8].iter().map(|h| id_of(&p, h)).collect();
    let got_all: Vec<Id> = c.wanted(now).into_iter().map(|(id, _)| id).collect();
    assert_eq!(
        &got_all[..want_ahead.len()],
        &want_ahead[..],
        "wanted() must request the heaviest ahead branch first instead of stalling behind weaker withheld headers"
    );
    let got_b = c.wanted_for(&peer_b, now);
    assert_eq!(
        &got_b[..want_ahead.len()],
        &want_ahead[..],
        "wanted_for(peer_b) must immediately return peer_b's heaviest branch"
    );
    drop(c);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn withheld_headers_on_the_heaviest_branch_cannot_starve_an_honest_branch_in_wanted() {
    let withheld_heavy = chain("starve-top-a", [0x11; 32], 35);
    let honest = chain("starve-top-b", [0x22; 32], 25);
    let lim = Limits {
        wanted_scan: 20,
        wanted_batch: 10,
        ..Limits::default()
    };
    let now = GENESIS + 30 * 40;
    let peer_a = Some("http://peer-a.test".to_string());
    let peer_b = Some("http://peer-b.test".to_string());

    // Test both `wanted()` and `wanted_for(peer_b)` independently across repeated failure/retry cycles
    // where the withheld heavy prefix becomes retryable again every round.
    for (label, use_for_peer) in [("wanted", false), ("wanted_for", true)] {
        let d = dir(&format!("starve-honest-{label}"));
        let mut c = open(&d, lim.clone());
        let p = c.params.clone();
        c.peer_connected(&peer_a, true, now);
        c.peer_connected(&peer_b, true, now);
        assert_eq!(c.offer_headers(&peer_a, &withheld_heavy, now).unwrap().status, "accepted");
        assert_eq!(c.offer_headers(&peer_b, &honest, now).unwrap().status, "accepted");

        let honest_ids: std::collections::HashSet<Id> = honest.iter().map(|h| id_of(&p, h)).collect();
        let withheld_ids: std::collections::HashSet<Id> = withheld_heavy.iter().map(|h| id_of(&p, h)).collect();
        let mut seen = std::collections::HashSet::new();

        for round in 0..15u64 {
            let t = now + round * lim.ask_retry;
            let got: Vec<Id> = if use_for_peer {
                c.wanted_for(&peer_b, t)
            } else {
                c.wanted(t).into_iter().map(|(id, _)| id).collect()
            };
            let honest_now: Vec<Id> = got.iter().copied().filter(|id| honest_ids.contains(id)).collect();
            assert!(
                !honest_now.is_empty(),
                "{label} round {round}: starved honest branch while withheld heavy prefix was eligible"
            );
            seen.extend(honest_now);

            // Fail only the withheld headers returned this round; earlier ones become retryable again.
            for bid in got {
                if withheld_ids.contains(&bid) {
                    c.asked(&peer_b, &bid, t);
                    c.ask_failed(&peer_b, &bid, t);
                    if !use_for_peer {
                        c.asked(&peer_a, &bid, t);
                        c.ask_failed(&peer_a, &bid, t);
                    }
                }
            }
        }
        assert_eq!(
            seen.len(),
            honest_ids.len(),
            "{label}: must cover the entire honest branch across retry cycles (saw {}/{})",
            seen.len(),
            honest_ids.len()
        );
        drop(c);
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[test]
fn multi_peer_wanted_for_scans_cannot_starve_an_honest_peer_via_cursor_interference() {
    let withheld_a = chain("starve-mp-a", [0x11; 32], 35);
    let withheld_c = chain("starve-mp-c", [0x33; 32], 30);
    let honest_b = chain("starve-mp-b", [0x22; 32], 25);
    let d = dir("starve-mp");
    let lim = Limits {
        wanted_scan: 20,
        wanted_batch: 10,
        want_peers: 3,
        ..Limits::default()
    };
    let mut c = open(&d, lim.clone());
    let p = c.params.clone();
    let now = GENESIS + 30 * 40;
    let peers: Vec<Option<String>> = (1..=5)
        .map(|i| Some(format!("http://peer-{i}.test")))
        .collect();
    for pr in &peers {
        c.peer_connected(pr, true, now);
    }
    // peer-1 offers heaviest withheld chain A, peer-2 offers withheld chain C, peer-5 offers honest chain B.
    // Because want_peers = 3 and peer-5 connects last, peer-5 is excluded from the initial candidates for
    // both A and C, yet peer-1..peer-4 hammering wanted_for() must never perturb peer-5's scan progress.
    assert_eq!(c.offer_headers(&peers[0], &withheld_a, now).unwrap().status, "accepted");
    assert_eq!(c.offer_headers(&peers[1], &withheld_c, now).unwrap().status, "accepted");
    assert_eq!(c.offer_headers(&peers[4], &honest_b, now).unwrap().status, "accepted");

    let honest_ids: std::collections::HashSet<Id> = honest_b.iter().map(|h| id_of(&p, h)).collect();
    let mut seen_p5 = std::collections::HashSet::new();
    for round in 0..20u64 {
        let t = now + round * lim.ask_retry;
        // Other peers and global wanted() actively scan every round.
        let _ = c.wanted(t);
        for other in &peers[..4] {
            let _ = c.wanted_for(other, t);
        }
        let got_p5 = c.wanted_for(&peers[4], t);
        for bid in got_p5 {
            if honest_ids.contains(&bid) {
                seen_p5.insert(bid);
            }
        }
    }
    assert_eq!(
        seen_p5.len(),
        honest_ids.len(),
        "peer-5 must discover every header of its honest branch despite concurrent scans by peers 1..4 (saw {}/{})",
        seen_p5.len(),
        honest_ids.len()
    );
    drop(c);
    let _ = std::fs::remove_dir_all(&d);
}
