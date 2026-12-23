//! The core's chain policy (07 §1, §2, §5) driven through its public calls on small test chains:
//! blocks from the future are held and released, bodies that wait for a parent connect with it,
//! headers with an unknown parent wait in a bounded list, what is kept of side branches is bounded
//! from its weakest end, and a chain that forks deeper than the reorg limit is refused.

use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::Arc;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;
/// A clock after every block time these tests build.
const LATE: u64 = GENESIS + 1_000_000;
const FUTURE_LIMIT: u64 = 120;
const FUTURE_KEEP: u64 = 7200;
const HEADER: usize = 194;

fn params() -> Arc<Params> {
    let tp = vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

/// A core in its own data folder, which goes away with it.
struct TestCore {
    core: Option<Core>,
    dir: PathBuf,
}

impl Deref for TestCore {
    type Target = Core;
    fn deref(&self) -> &Core {
        self.core.as_ref().unwrap()
    }
}

impl DerefMut for TestCore {
    fn deref_mut(&mut self) -> &mut Core {
        self.core.as_mut().unwrap()
    }
}

impl Drop for TestCore {
    fn drop(&mut self) {
        // the store's connection is closed before its folder is removed
        self.core.take();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn open_with(name: &str, lim: Limits, min_work: U512) -> TestCore {
    let dir = std::env::temp_dir().join(format!("goose-chain-policy-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::open(params(), &dir, None, &[], min_work, lim).unwrap();
    TestCore { core: Some(core), dir }
}

fn open(name: &str, lim: Limits) -> TestCore {
    open_with(name, lim, U512::ZERO)
}

/// One block on the core's tip at clock `now`, not given to the core.
fn build(core: &mut Core, miner: u8, now: u64) -> Vec<u8> {
    let p = core.params.clone();
    let t = core.template([miner; 32], &[], now, 0).unwrap();
    let (h, b) = (t.header.unwrap(), t.body.unwrap());
    let mut hdr = h;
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
    hdr.extend_from_slice(&b);
    hdr
}

/// `n` blocks that follow `prefix`, each `step` seconds after the one before, by `miner` (another
/// miner makes another chain). Only the new blocks are returned.
fn chain(name: &str, prefix: &[Vec<u8>], n: usize, miner: u8, step: u64) -> Vec<Vec<u8>> {
    let mut c = open(name, Limits::default());
    for b in prefix {
        assert_eq!(c.offer_block(&None, b, LATE).unwrap().status, "accepted");
    }
    let mut out = Vec::new();
    for _ in 0..n {
        let now = c.tip.time + step;
        let b = build(&mut c, miner, now);
        assert_eq!(c.offer_block(&None, &b, LATE).unwrap().status, "accepted");
        out.push(b);
    }
    out
}

fn time_of(block: &[u8]) -> u64 {
    u64::from_le_bytes(block[42..50].try_into().unwrap())
}

fn hdr(block: &[u8]) -> Vec<u8> {
    block[..HEADER].to_vec()
}

fn hdrs(blocks: &[Vec<u8>]) -> Vec<Vec<u8>> {
    blocks.iter().map(|b| hdr(b)).collect()
}

fn id(core: &Core, block: &[u8]) -> [u8; 32] {
    core.bid(&block[..HEADER])
}

fn kept(core: &Core, blocks: &[Vec<u8>]) -> Vec<bool> {
    blocks
        .iter()
        .map(|b| core.status(&id(core, b)).unwrap() != "unknown")
        .collect()
}

/// The same block with a nonce that does not meet its target.
fn without_work(core: &Core, block: &[u8]) -> Vec<u8> {
    let mut b = block.to_vec();
    let mut target = [0u8; 32];
    target.copy_from_slice(&b[50..82]);
    for nonce in 0u64.. {
        b[186..194].copy_from_slice(&nonce.to_le_bytes());
        if !pow::meets_target(&pow::pow_hash(&core.params, &b[..HEADER]), &target) {
            return b;
        }
    }
    unreachable!()
}

/// The body of `bodied` offered for the block `named` (they differ in a test of a wrong body).
fn body(c: &mut Core, from: &Option<String>, named: &[u8], bodied: &[u8], now: u64) -> goose_node::Res {
    let i = id(c, named);
    c.offer_body(from, &i, &bodied[HEADER..], now).unwrap()
}

fn peer(s: &str) -> Option<String> {
    Some(s.to_string())
}

// ------------------------------------------------------------ blocks from the future (07 §1)

#[test]
fn a_block_ahead_of_the_clock_is_held_and_tick_releases_it_when_the_clock_catches_up() {
    let blocks = chain("hold-a", &[], 1, 0x11, 500);
    let (b1, t1) = (&blocks[0], time_of(&blocks[0]));
    let mut c = open("hold-a-c", Limits::default());
    let r = c.offer_block(&None, b1, t1 - FUTURE_LIMIT - 1).unwrap();
    assert_eq!(r.status, "held");
    assert_eq!((r.penalty, r.relay, r.code), (0, false, None));
    let bid = id(&c, b1);
    assert_eq!(c.status(&bid).unwrap(), "held");
    assert_eq!((c.tip.height, c.held.len()), (0, 1));
    // the clock has not moved enough: nothing happens
    let ev = c.tick(t1 - FUTURE_LIMIT - 1).unwrap();
    assert!(ev.iter().all(|e| e.kind != "tip"));
    assert_eq!(c.tip.height, 0);
    // exactly the limit ahead is no longer "more than" the limit: the block connects
    let ev = c.tick(t1 - FUTURE_LIMIT).unwrap();
    assert!(ev.iter().any(|e| e.kind == "tip"));
    assert_eq!(c.tip.height, 1);
    assert_eq!(c.status(&bid).unwrap(), "best");
    assert!(c.held.is_empty());
}

#[test]
fn a_block_exactly_at_the_limit_connects_at_once() {
    let blocks = chain("hold-b", &[], 1, 0x11, 500);
    let mut c = open("hold-b-c", Limits::default());
    let r = c
        .offer_block(&None, &blocks[0], time_of(&blocks[0]) - FUTURE_LIMIT)
        .unwrap();
    assert_eq!(r.status, "accepted");
    assert_eq!((c.tip.height, c.held.len()), (1, 0));
}

#[test]
fn holding_never_marks_a_block_invalid_or_costs_its_sender_points() {
    let blocks = chain("hold-c", &[], 1, 0x11, 500);
    let mut c = open("hold-c-c", Limits::default());
    let far = time_of(&blocks[0]) - 600;
    let r = c.offer_block(&peer("p"), &blocks[0], far).unwrap();
    assert_eq!((r.status, r.penalty), ("held", 0));
    // the same block again is the same entry
    let r = c.offer_block(&peer("p"), &blocks[0], far).unwrap();
    assert_eq!((r.status, r.penalty), ("known", 0));
    assert_eq!(c.held.len(), 1);
    assert_eq!(c.status(&id(&c, &blocks[0])).unwrap(), "held");
}

#[test]
fn a_block_more_than_two_hours_ahead_is_not_kept_at_all() {
    let blocks = chain("hold-d", &[], 1, 0x11, 500);
    let (b1, t1) = (&blocks[0], time_of(&blocks[0]));
    let mut c = open("hold-d-c", Limits::default());
    let r = c.offer_block(&None, b1, t1 - FUTURE_KEEP - 1).unwrap();
    assert_eq!((r.status, r.penalty), ("too_far", 0));
    assert_eq!(c.status(&id(&c, b1)).unwrap(), "unknown");
    assert!(c.held.is_empty());
    // two hours ahead exactly is still kept (held)
    let r = c.offer_block(&None, b1, t1 - FUTURE_KEEP).unwrap();
    assert_eq!(r.status, "held");
}

#[test]
fn a_block_is_held_only_after_its_header_passed_with_its_proof_of_work() {
    let blocks = chain("hold-e", &[], 2, 0x11, 500);
    let mut c = open("hold-e-c", Limits::default());
    let far = time_of(&blocks[0]) - 600;
    let bad = without_work(&c, &blocks[0]);
    let r = c.offer_block(&None, &bad, far).unwrap();
    assert_eq!((r.status, r.code.as_deref()), ("invalid_header", Some("E_POW")));
    assert!(c.held.is_empty());
    // a block whose parent is not known is not held either
    let r = c.offer_block(&None, &blocks[1], far + 500).unwrap();
    assert_eq!(r.status, "unknown_parent");
    assert!(c.held.is_empty());
}

#[test]
fn a_full_hold_list_drops_the_block_that_is_furthest_ahead() {
    let lim = Limits {
        hold_max: 2,
        ..Limits::default()
    };
    let b1 = chain("hold-f1", &[], 1, 0x11, 500).remove(0);
    let b2 = chain("hold-f2", &[], 1, 0x12, 600).remove(0);
    let b3 = chain("hold-f3", &[], 1, 0x13, 700).remove(0);
    let b4 = chain("hold-f4", &[], 1, 0x14, 800).remove(0);
    let mut c = open("hold-f-c", lim);
    let clock = GENESIS + 300; // every block is more than the limit ahead, and less than two hours
    assert_eq!(c.offer_block(&None, &b3, clock).unwrap().status, "held");
    assert_eq!(c.offer_block(&None, &b2, clock).unwrap().status, "held");
    // one that is further ahead than all of them finds no room
    let r = c.offer_block(&None, &b4, clock).unwrap();
    assert_eq!((r.status, r.penalty), ("hold_full", 0));
    assert!(!c.held.contains(&id(&c, &b4)));
    // one that is nearer takes the place of the furthest
    assert_eq!(c.offer_block(&None, &b1, clock).unwrap().status, "held");
    assert_eq!(c.held.len(), 2);
    assert!(c.held.contains(&id(&c, &b1)) && c.held.contains(&id(&c, &b2)));
    assert!(!c.held.contains(&id(&c, &b3)));
    assert_eq!(c.status(&id(&c, &b3)).unwrap(), "header");
    // of the two dropped ones only the headers still count for the bound on side branches
    assert_eq!(c.side.size, (b1.len() + b2.len() + 2 * HEADER) as u64);
    // and the held ones are released as their time comes
    c.tick(time_of(&b1) - FUTURE_LIMIT).unwrap();
    assert_eq!(c.tip.height, 1);
    assert_eq!(c.tip.id, id(&c, &b1));
}

#[test]
fn a_child_that_is_ahead_when_its_parent_connects_is_held_until_its_time() {
    let blocks = chain("hold-g", &[], 2, 0x11, 500);
    let (b1, b2) = (&blocks[0], &blocks[1]);
    let (t1, t2) = (time_of(b1), time_of(b2));
    let mut c = open("hold-g-c", Limits::default());
    assert_eq!(c.offer_headers(&None, &hdrs(&blocks), LATE).unwrap().status, "accepted");
    // the child's body comes first, at a clock where it is not ahead: it waits for its parent
    assert_eq!(body(&mut c, &None, b2, b2, t2).status, "pending_parent");
    // the parent connects at a clock that is behind the child by more than the limit
    let early = t2 - 200;
    assert!(early >= t1 && t2 > early + FUTURE_LIMIT);
    assert_eq!(body(&mut c, &None, b1, b1, early).status, "accepted");
    assert_eq!(c.tip.height, 1);
    assert_eq!(c.status(&id(&c, b2)).unwrap(), "held");
    // when its time comes it connects
    c.tick(t2 - FUTURE_LIMIT - 1).unwrap();
    assert_eq!(c.tip.height, 1);
    c.tick(t2 - FUTURE_LIMIT).unwrap();
    assert_eq!((c.tip.height, c.status(&id(&c, b2)).unwrap()), (2, "best"));
}

#[test]
fn a_held_block_takes_its_held_descendants_with_it_when_released() {
    let blocks = chain("hold-h", &[], 3, 0x11, 30);
    let mut c = open("hold-h-c", Limits::default());
    let t1 = time_of(&blocks[0]);
    assert_eq!(c.offer_block(&None, &blocks[0], t1 - 300).unwrap().status, "held");
    // the others come at a clock where they are not ahead: their parent is not connected, so they wait
    let due = time_of(&blocks[2]) - FUTURE_LIMIT;
    for b in &blocks[1..] {
        assert_eq!(c.offer_block(&None, b, due).unwrap().status, "pending_parent");
        assert_ne!(c.status(&id(&c, b)).unwrap(), "held");
    }
    assert_eq!((c.held.len(), c.tip.height), (1, 0));
    // the first is released by the tick and takes the two that waited for it
    c.tick(due).unwrap();
    assert_eq!(c.tip.height, 3);
    assert!(c.held.is_empty());
}

/// A core whose hold list has room for one block. `far`, with a header and a body from peer `a`, was
/// held at `clock` and then dropped for `near`, which is not as far ahead.
fn dropped_from_the_hold_list(name: &str, peers: &[&str], clock: u64) -> (TestCore, Vec<u8>) {
    let near = chain(&format!("{name}-near"), &[], 1, 0x11, 500).remove(0);
    let far = chain(&format!("{name}-far"), &[], 1, 0x12, 700).remove(0);
    let lim = Limits {
        hold_max: 1,
        ..Limits::default()
    };
    let mut c = open(name, lim);
    for p in peers {
        c.peer_connected(&peer(p), true, clock);
    }
    let (a, far_id) = (peer("a"), id(&c, &far));
    assert_eq!(c.offer_headers(&a, &[hdr(&far)], clock).unwrap().status, "accepted");
    assert_eq!(c.wanted_for(&a, clock), vec![far_id]);
    c.asked(&a, &far_id, clock);
    assert_eq!(body(&mut c, &a, &far, &far, clock).status, "held");
    assert_eq!(c.offer_block(&None, &near, clock).unwrap().status, "held");
    assert_eq!(c.status(&far_id).unwrap(), "header");
    assert!(c.missing.contains_key(&far_id));
    (c, far)
}

#[test]
fn a_block_dropped_from_the_hold_list_is_asked_for_again_once_it_can_connect() {
    let clock = GENESIS + 300;
    let (mut c, far) = dropped_from_the_hold_list("hold-again", &["a"], clock);
    let (a, far_id, due) = (peer("a"), id(&c, &far), time_of(&far) - FUTURE_LIMIT);
    // not before: it would only be dropped again
    for t in [clock, clock + 1, due - 1] {
        assert!(c.wanted_for(&a, t).is_empty(), "asked {} seconds early", due - t);
    }
    // the peer that gave it is asked once more, and this time the block connects
    assert_eq!(c.wanted_for(&a, due), vec![far_id]);
    c.asked(&a, &far_id, due);
    assert!(c.wanted_for(&a, due).is_empty());
    assert_eq!(body(&mut c, &a, &far, &far, due).status, "accepted");
}

#[test]
fn a_peer_never_asked_for_a_dropped_block_is_not_asked_before_it_can_connect_either() {
    let clock = GENESIS + 300;
    let (mut c, far) = dropped_from_the_hold_list("hold-other", &["a", "b"], clock);
    let (b, far_id, due) = (peer("b"), id(&c, &far), time_of(&far) - FUTURE_LIMIT);
    for t in [clock, clock + 1, due - 1] {
        assert!(c.wanted_for(&b, t).is_empty(), "asked {} seconds early", due - t);
    }
    assert_eq!(c.wanted_for(&b, due), vec![far_id]);
}

#[test]
fn a_child_that_takes_the_last_place_on_the_hold_list_leaves_the_dropped_block_missing() {
    let blocks = chain("hold-i", &[], 2, 0x11, 500);
    let far = chain("hold-i-far", &[], 1, 0x12, 1500).remove(0);
    let (b1, b2, t2) = (&blocks[0], &blocks[1], time_of(&blocks[1]));
    let lim = Limits {
        hold_max: 1,
        ..Limits::default()
    };
    let mut c = open("hold-i-c", lim);
    let (far_id, early) = (id(&c, &far), t2 - 200);
    assert_eq!(c.offer_block(&None, &far, early).unwrap().status, "held");
    assert_eq!(c.offer_headers(&None, &hdrs(&blocks), LATE).unwrap().status, "accepted");
    assert_eq!(body(&mut c, &None, b2, b2, t2).status, "pending_parent");
    // the parent connects at a clock that is behind the child: the child is held in place of `far`
    assert_eq!(body(&mut c, &None, b1, b1, early).status, "accepted");
    assert_eq!(c.status(&id(&c, b2)).unwrap(), "held");
    assert_eq!(c.status(&far_id).unwrap(), "header");
    assert!(c.missing.contains_key(&far_id));
    assert_eq!(c.side.size, (b2.len() + HEADER) as u64);
    // its body went with it: the same body is not "known", and it connects when its time has come
    assert_eq!(body(&mut c, &None, &far, &far, early).status, "hold_full");
    let due = time_of(&far) - FUTURE_LIMIT;
    assert_eq!(body(&mut c, &None, &far, &far, due).status, "accepted");
}

#[test]
fn a_block_that_finds_no_place_on_the_hold_list_after_a_restart_is_missing() {
    let near = chain("hold-j-near", &[], 1, 0x11, 500).remove(0);
    let far = chain("hold-j-far", &[], 1, 0x12, 700).remove(0);
    let clock = GENESIS + 300;
    let mut c = open("hold-j", Limits::default());
    for b in [&near, &far] {
        assert_eq!(c.offer_block(&None, b, clock).unwrap().status, "held");
    }
    // the same data folder again, with room for one block
    c.core.take();
    let lim = Limits {
        hold_max: 1,
        ..Limits::default()
    };
    c.core = Some(Core::open(params(), &c.dir, None, &[], U512::ZERO, lim).unwrap());
    c.tick(clock).unwrap();
    let (near_id, far_id) = (id(&c, &near), id(&c, &far));
    assert_eq!(c.status(&near_id).unwrap(), "held");
    assert_eq!(c.status(&far_id).unwrap(), "header");
    assert!(c.missing.contains_key(&far_id));
    let due = time_of(&far) - FUTURE_LIMIT;
    assert_eq!(body(&mut c, &None, &far, &far, due).status, "accepted");
}

#[test]
fn a_forgotten_header_that_comes_again_is_asked_for_again() {
    let b1 = chain("again", &[], 1, 0x11, 500).remove(0);
    let mut c = open("again-c", Limits::default());
    let (a, bid) = (peer("a"), id(&c, &b1));
    c.peer_connected(&a, true, LATE);
    c.offer_headers(&a, &[hdr(&b1)], LATE).unwrap();
    c.asked(&a, &bid, LATE);
    // 24 hours without the body: the header is forgotten, and what was asked for it with it
    let later = LATE + 24 * 3600;
    c.tick(later).unwrap();
    assert_eq!(c.status(&bid).unwrap(), "unknown");
    assert_eq!(c.offer_headers(&a, &[hdr(&b1)], later).unwrap().status, "accepted");
    assert_eq!(c.wanted_for(&a, later), vec![bid]);
}

// ------------------------------------------------------------ connecting what waits for a parent

#[test]
fn bodies_that_wait_for_their_parent_connect_when_it_does() {
    let blocks = chain("kids-a", &[], 4, 0x11, 30);
    let mut c = open("kids-a-c", Limits::default());
    assert_eq!(c.offer_headers(&None, &hdrs(&blocks), LATE).unwrap().status, "accepted");
    for b in blocks.iter().skip(1).rev() {
        let r = body(&mut c, &None, b, b, LATE);
        assert_eq!((r.status, r.penalty), ("pending_parent", 0));
    }
    assert_eq!(c.tip.height, 0);
    let r = body(&mut c, &None, &blocks[0], &blocks[0], LATE);
    assert_eq!(r.status, "accepted");
    assert_eq!(c.tip.height, 4);
    assert_eq!(c.tip.id, id(&c, &blocks[3]));
    for b in &blocks {
        assert_eq!(c.status(&id(&c, b)).unwrap(), "best");
    }
}

#[test]
fn a_body_that_does_not_fit_its_header_is_refused_and_the_right_one_connects_the_waiting_child() {
    let blocks = chain("kids-b", &[], 2, 0x11, 30);
    let mut c = open("kids-b-c", Limits::default());
    assert_eq!(c.offer_headers(&None, &hdrs(&blocks), LATE).unwrap().status, "accepted");
    let r = body(&mut c, &None, &blocks[1], &blocks[1], LATE);
    assert_eq!(r.status, "pending_parent");
    let bid = id(&c, &blocks[0]);
    let r = c.offer_body(&None, &bid, &[0u8; 5], LATE).unwrap();
    assert_eq!((r.status, r.penalty > 0), ("wrong_body", true));
    assert_eq!(c.tip.height, 0);
    assert_ne!(c.status(&id(&c, &blocks[1])).unwrap(), "best");
    let r = body(&mut c, &None, &blocks[0], &blocks[0], LATE);
    assert_eq!(r.status, "accepted");
    assert_eq!((c.tip.height, c.tip.id), (2, id(&c, &blocks[1])));
}

// ------------------------------------------------------------ headers with an unknown parent (07 §5)

#[test]
fn a_header_with_an_unknown_parent_waits_and_is_taken_when_its_parent_comes() {
    let blocks = chain("orph-a", &[], 3, 0x11, 30);
    let mut c = open("orph-a-c", Limits::default());
    let p = peer("p");
    let r = c.offer_headers(&p, &[hdr(&blocks[2])], LATE).unwrap();
    assert_eq!((r.status, r.penalty), ("unknown_parent", 0));
    assert_eq!(r.want, vec![id(&c, &blocks[1])]);
    assert_eq!(c.orphans.len(), 1);
    assert_eq!(c.status(&id(&c, &blocks[2])).unwrap(), "unknown");
    let r = c.offer_headers(&p, &[hdr(&blocks[1])], LATE).unwrap();
    assert_eq!((r.status, r.want), ("unknown_parent", vec![id(&c, &blocks[0])]));
    assert_eq!(c.orphans.len(), 2);
    // the first header comes: the two that waited for it take the normal path
    assert_eq!(
        c.offer_headers(&p, &[hdr(&blocks[0])], LATE).unwrap().status,
        "accepted"
    );
    assert_eq!(c.orphans.len(), 0);
    for b in &blocks {
        assert_eq!(c.status(&id(&c, b)).unwrap(), "header");
    }
    // and their bodies connect
    for b in &blocks {
        body(&mut c, &p, b, b, LATE);
    }
    assert_eq!(c.tip.height, 3);
}

#[test]
fn a_header_with_an_unknown_parent_costs_no_proof_of_work_and_no_points() {
    let blocks = chain("orph-b", &[], 2, 0x11, 30);
    let mut c = open("orph-b-c", Limits::default());
    // an unknown parent: kept for later whatever its work, nothing is judged yet
    let spoiled = without_work(&c, &blocks[1]);
    let r = c.offer_headers(&None, &[spoiled[..HEADER].to_vec()], LATE).unwrap();
    assert_eq!((r.status, r.penalty), ("unknown_parent", 0));
    assert_eq!(c.orphans.len(), 1);
    // on a known parent the same fault is judged and costs points
    let spoiled = without_work(&c, &blocks[0]);
    let r = c.offer_headers(&None, &[spoiled[..HEADER].to_vec()], LATE).unwrap();
    assert_eq!((r.status, r.code.as_deref()), ("invalid_header", Some("E_POW")));
    assert!(r.penalty > 0);
}

#[test]
fn the_orphan_list_is_bounded_for_each_peer_and_in_all() {
    let lim = Limits {
        orphans_per_peer: 2,
        orphans_total: 3,
        ..Limits::default()
    };
    let blocks = chain("orph-c", &[], 8, 0x11, 30);
    let mut c = open("orph-c-c", lim.clone());
    let at = |i: usize| id(&c, &blocks[i]);
    let ids: Vec<_> = (0..8).map(at).collect();
    for i in [7usize, 6, 5] {
        c.offer_headers(&peer("a"), &[hdr(&blocks[i])], LATE).unwrap();
    }
    // a third from one peer pushes that peer's oldest out
    assert_eq!(c.orphans.len(), 2);
    assert!(!c.orphans.contains(&ids[7]) && c.orphans.contains(&ids[6]) && c.orphans.contains(&ids[5]));
    c.offer_headers(&peer("b"), &[hdr(&blocks[4])], LATE).unwrap();
    assert_eq!(c.orphans.len(), 3);
    // a fourth in all pushes the one that has waited longest out
    c.offer_headers(&peer("c"), &[hdr(&blocks[3])], LATE).unwrap();
    assert_eq!(c.orphans.len(), 3);
    assert!(!c.orphans.contains(&ids[6]));
    for i in [5usize, 4, 3] {
        assert!(c.orphans.contains(&ids[i]), "block {i} was pushed out");
    }
    // one call keeps no more than the per-peer bound from a long sequence
    let mut d = open("orph-c-d", lim);
    let r = d.offer_headers(&peer("a"), &hdrs(&blocks[4..8]), LATE).unwrap();
    assert_eq!(r.status, "unknown_parent");
    assert_eq!(d.orphans.len(), 2);
    assert!(d.orphans.contains(&ids[4]) && d.orphans.contains(&ids[5]));
    assert!(!d.orphans.contains(&ids[6]) && !d.orphans.contains(&ids[7]));
}

// ------------------------------------------------------------ what is kept of side branches (07 §2)

#[test]
fn the_bound_on_side_branches_cuts_the_weakest_leaf_first_and_keeps_the_best_chain() {
    let main = chain("side-m", &[], 3, 0x11, 30);
    let a = chain("side-a", &[], 4, 0x21, 30);
    let b = chain("side-b", &[], 5, 0x22, 30);
    let cc = chain("side-c", &[], 6, 0x23, 30);
    let lim = Limits {
        side_blocks: 6,
        ..Limits::default()
    };
    let mut c = open("side-c-core", lim);
    for x in &main {
        assert_eq!(c.offer_block(&None, x, LATE).unwrap().status, "accepted");
    }
    assert_eq!(c.offer_headers(&None, &hdrs(&b), LATE).unwrap().status, "accepted");
    assert_eq!((kept(&c, &b), c.tip.height), (vec![true; 5], 3));
    // a weaker branch comes later: the other is the way forward and the two are within the bound
    assert_eq!(c.offer_headers(&None, &hdrs(&a), LATE).unwrap().status, "accepted");
    assert_eq!((kept(&c, &b), kept(&c, &a)), (vec![true; 5], vec![true; 4]));
    // a still stronger one: the two that are behind now count, and the weakest goes from its end
    assert_eq!(c.offer_headers(&None, &hdrs(&cc), LATE).unwrap().status, "accepted");
    assert_eq!(kept(&c, &cc), vec![true; 6]);
    assert_eq!(kept(&c, &b), vec![true; 5]);
    assert_eq!(kept(&c, &a), vec![true, false, false, false]);
    assert!(c.side.len() <= 12);
    // the best chain is untouched
    for (h, x) in main.iter().enumerate() {
        assert_eq!(c.id_at(h as u64 + 1).unwrap(), Some(id(&c, x)));
    }
    assert_eq!(c.tip.height, 3);
    // a header that was cut is new again when it is offered later
    assert_eq!(c.status(&id(&c, &a[3])).unwrap(), "unknown");
}

#[test]
fn the_bound_on_side_branches_in_bytes_is_applied_by_the_next_call() {
    let main = chain("bytes-m", &[], 3, 0x11, 30);
    let a = chain("bytes-a", &[], 6, 0x21, 30);
    let lim = Limits {
        side_bytes: HEADER as u64 * 4,
        ..Limits::default()
    };
    let mut c = open("bytes-c", lim);
    for x in &main[..2] {
        c.offer_block(&None, x, LATE).unwrap();
    }
    c.offer_headers(&None, &hdrs(&a), LATE).unwrap();
    // a call does not trim the headers that it took itself
    assert_eq!(c.side.len(), 6);
    // the next call does: the bytes count
    assert_eq!(c.offer_block(&None, &main[2], LATE).unwrap().status, "accepted");
    assert_eq!(kept(&c, &a), vec![true, true, true, false, false, false]);
    assert_eq!((c.side.len(), c.side.size), (3, HEADER as u64 * 3));
    assert_eq!(c.tip.height, 3);
}

// ------------------------------------------------------------ the reorg limit (07 §2)

#[test]
fn the_reorg_limit_refuses_only_what_is_over_it() {
    let lim = Limits {
        reorg_limit: 10,
        ..Limits::default()
    };
    let w = U512::from_u64(7);
    assert!(!lim.reorg_refused(&U512::ZERO, &w));
    assert!(!lim.reorg_refused(&U512::from_u64(70), &w)); // own = REORG_LIMIT * work(fork)
    assert!(lim.reorg_refused(&U512::from_u64(71), &w));
}

fn deep_fork(name: &str) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let main = chain(&format!("{name}-m"), &[], 40, 0x11, 30);
    let fork = chain(&format!("{name}-f"), &main[..20], 25, 0x22, 30);
    (main, fork)
}

#[test]
fn a_chain_that_forks_deeper_than_the_limit_is_refused_before_any_proof_of_work() {
    let (main, fork) = deep_fork("deep-a");
    let lim = Limits {
        reorg_limit: 15,
        ..Limits::default()
    };
    let mut c = open("deep-a-c", lim);
    for b in &main {
        assert_eq!(c.offer_block(&None, b, LATE).unwrap().status, "accepted");
    }
    // the last header has no valid proof of work: the refusal comes first
    let mut hs = hdrs(&fork);
    hs[24] = without_work(&c, &fork[24])[..HEADER].to_vec();
    let r = c.offer_headers(&None, &hs, LATE).unwrap();
    assert_eq!(
        (r.status, r.code.as_deref(), r.penalty),
        ("refused_deep", Some("REORG_LIMIT"), 0)
    );
    assert!(c.alarms().iter().any(|a| a.kind == "reorg"));
    assert_eq!(c.status(&id(&c, &fork[1])).unwrap(), "unknown");
    assert_eq!(c.tip.height, 40);
    // a correct sequence is refused the same way
    let r = c.offer_headers(&None, &hdrs(&fork), LATE).unwrap();
    assert_eq!((r.status, r.penalty), ("refused_deep", 0));
    assert_eq!(kept(&c, &fork), vec![false; 25]);
}

#[test]
fn a_chain_within_the_limit_is_taken_and_then_wins() {
    let (main, fork) = deep_fork("deep-b");
    let lim = Limits {
        reorg_limit: 25,
        ..Limits::default()
    };
    let mut c = open("deep-b-c", lim);
    for b in &main {
        c.offer_block(&None, b, LATE).unwrap();
    }
    let mut hs = hdrs(&fork);
    hs[24] = without_work(&c, &fork[24])[..HEADER].to_vec();
    let r = c.offer_headers(&None, &hs, LATE).unwrap();
    assert_eq!((r.status, r.code.as_deref()), ("invalid_header", Some("E_POW")));
    assert_eq!(c.offer_headers(&None, &hdrs(&fork), LATE).unwrap().status, "accepted");
    let mut events = Vec::new();
    for b in &fork {
        events.extend(body(&mut c, &None, b, b, LATE).events);
    }
    assert_eq!((c.tip.height, c.tip.id), (45, id(&c, &fork[24])));
    assert!(events.iter().any(|e| e.kind == "reorg"));
    assert!(!c.alarms().iter().any(|a| a.kind == "reorg"));
}

#[test]
fn the_reorg_limit_does_not_apply_while_the_node_is_catching_up() {
    let (main, fork) = deep_fork("deep-c");
    let lim = Limits {
        reorg_limit: 15,
        ..Limits::default()
    };
    let mut c = open_with("deep-c-c", lim, U512::from_u64(u64::MAX).mul_u64(u64::MAX));
    for b in &main {
        c.offer_block(&None, b, LATE).unwrap();
    }
    assert!(c.catching_up());
    assert_eq!(c.offer_headers(&None, &hdrs(&fork), LATE).unwrap().status, "accepted");
    assert!(!c.alarms().iter().any(|a| a.kind == "reorg"));
}

#[test]
fn a_branch_taken_within_the_limit_does_not_take_over_once_it_is_deeper_than_the_limit() {
    let (main, fork) = deep_fork("deep-d");
    let lim = Limits {
        reorg_limit: 15,
        ..Limits::default()
    };
    let mut c = open("deep-d-c", lim);
    for b in &main[..22] {
        c.offer_block(&None, b, LATE).unwrap();
    }
    // two blocks above the fork: well inside the limit
    assert_eq!(c.offer_headers(&None, &hdrs(&fork), LATE).unwrap().status, "accepted");
    for b in &main[22..] {
        c.offer_block(&None, b, LATE).unwrap();
    }
    assert_eq!(c.tip.height, 40);
    // the bodies come now: the branch is valid but the node's chain is 20 blocks above the fork
    for b in &fork {
        let r = body(&mut c, &None, b, b, LATE);
        assert_eq!((r.status, r.penalty), ("accepted", 0));
    }
    assert_eq!((c.tip.height, c.tip.id), (40, id(&c, &main[39])));
    assert_eq!(c.status(&id(&c, &fork[24])).unwrap(), "valid");
    assert!(c.alarms().iter().any(|a| a.kind == "reorg"));
}
