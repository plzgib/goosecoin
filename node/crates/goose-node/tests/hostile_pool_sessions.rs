//! The goose pool's shares, window, split and sessions, called directly (no sockets): which shares
//! count, what the window holds, how the split of a found block is made from it, that a block is
//! counted once, the sign-in limits, and that a full pool makes room only by ending a session that
//! never had a share accepted, while every share already counted stays in the window.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::mine::pool::{signin_context, signin_message, Pool, Work};
use goose_node::mine::PoolLimits;
use goose_node::testnet::{test_values, TEST_PARAMS};
use goose_rules::bigint::U512;
use goose_rules::block::decode_block;
use goose_rules::crypto;
use goose_rules::hash::{address_of, Addr};
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;
const T0: u64 = GENESIS + 30;
const NAME: &str = "pool.example";
const OPERATOR: Addr = [0x55; 32];

/// The test network with `NAME=N` changes (also of parameters the command line does not change).
fn params(extra: &[&str]) -> Arc<Params> {
    let mut tp = vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")];
    let mut other = Vec::new();
    for x in extra {
        let (k, n) = x.split_once('=').unwrap();
        if TEST_PARAMS.contains(&k) {
            tp.push(x.to_string());
        } else {
            other.push((k, n.parse::<u64>().unwrap()));
        }
    }
    let mut v = test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap();
    for (k, n) in other {
        assert!(v.set(k, n), "{k}");
    }
    Arc::new(Params::new(v).unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-pool-sessions-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Env {
    d: PathBuf,
    p: Arc<Params>,
    core: Core,
    pool: Pool,
    op: Addr,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.d);
    }
}

fn open_pool(p: &Arc<Params>, d: &Path, lim: PoolLimits, op: Addr) -> Pool {
    Pool::open(p.clone(), op, &d.join("pool"), NAME, lim, Some(1000)).unwrap()
}

fn env(name: &str, lim: PoolLimits, extra: &[&str]) -> Env {
    env_of(name, lim, extra, OPERATOR)
}

/// A pool whose operator's address is `op`.
fn env_of(name: &str, lim: PoolLimits, extra: &[&str], op: Addr) -> Env {
    let d = dir(name);
    let p = params(extra);
    let core = Core::open(p.clone(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let pool = open_pool(&p, &d, lim, op);
    Env { d, p, core, pool, op }
}

/// The address of test wallet `i`.
fn addr(i: u8) -> Addr {
    address_of(&crypto::wallet_keys(&[i; 32]).0)
}

impl Env {
    /// Wallet `i` signs in from `peer` at `now` (its sign-in runs out at `expiry`): the session, or
    /// the word of the refusal.
    fn hello_until(&mut self, i: u8, peer: &str, now: u64, expiry: u64) -> Result<String, &'static str> {
        let (pk, sk) = crypto::wallet_keys(&[i; 32]);
        let sig = crypto::sign(
            &sk,
            &signin_message(&self.p, NAME, expiry),
            &signin_context(&self.p),
            &[9u8; 32],
        );
        match self
            .pool
            .hello(&mut self.core, address_of(&pk), &pk, expiry, &sig, peer, now, true)
            .unwrap()
        {
            Ok(h) => Ok(h.session),
            Err(r) => Err(r.word),
        }
    }

    fn hello(&mut self, i: u8, peer: &str, now: u64) -> Result<String, &'static str> {
        self.hello_until(i, peer, now, T0 + 20_000)
    }

    fn work(&mut self, session: &str, now: u64) -> Result<Work, &'static str> {
        self.pool
            .work(&mut self.core, session, now, true)
            .unwrap()
            .map_err(|r| r.word)
    }

    fn share(&mut self, session: &str, job: &str, nonce: u64, now: u64) -> Result<bool, &'static str> {
        self.pool
            .share(&mut self.core, session, job, nonce, now, true)
            .unwrap()
            .map_err(|r| r.word)
    }

    /// Asks for work and hands in one share of the kind wanted: (the answer, the job, the nonce).
    fn mine(&mut self, session: &str, kind: Kind, now: u64) -> (Result<bool, &'static str>, String, u64) {
        let w = self.work(session, now).unwrap();
        let n = nonce(&self.p, &w, kind, 0);
        (self.share(session, &w.job, n, now), w.job, n)
    }

    /// The pool starts again from its file (its sessions are gone).
    fn restart(&mut self, lim: PoolLimits) {
        self.pool = open_pool(&self.p, &self.d, lim, self.op);
    }

    /// The sessions that ended (session, why), from the pool's tick at `now`.
    fn ended(&mut self, now: u64) -> Vec<(String, String)> {
        let ev = self.pool.tick(&mut self.core, now, true).unwrap();
        ev.iter()
            .filter(|x| x["kind"] == "session_end")
            .map(|x| (x["session"].as_str().unwrap().into(), x["why"].as_str().unwrap().into()))
            .collect()
    }

    fn window(&mut self, now: u64) -> Vec<(Addr, usize)> {
        self.pool.status(now, true).window
    }

    /// The split of the block at the tip.
    fn tip_split(&self) -> Vec<(Addr, u32)> {
        let raw = self.core.block(&self.core.tip.id).unwrap().unwrap();
        decode_block(&self.p, &raw).unwrap().1.split
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Low,   // misses the share target
    Share, // meets the share target, not the block's
    Block, // meets the block's target
}

/// The first nonce from `from` of the kind wanted for this work.
fn nonce(p: &Params, w: &Work, kind: Kind, from: u64) -> u64 {
    let mut h = w.header.clone();
    for n in from.. {
        h[186..194].copy_from_slice(&n.to_le_bytes());
        let x = pow::pow_hash_at(p, &h, w.height);
        let got = if pow::meets_target(&x, &w.target) {
            Kind::Block
        } else if pow::meets_target(&x, &w.share_target) {
            Kind::Share
        } else {
            Kind::Low
        };
        if got == kind {
            return n;
        }
    }
    unreachable!()
}

fn lim() -> PoolLimits {
    PoolLimits {
        signins_per_minute: 1000,
        ..PoolLimits::default()
    }
}

// ---------------------------------------------------------------- shares

#[test]
fn no_work_while_the_clock_is_before_the_tips_time_and_work_after() {
    // 07 §3: at height 0 the tip is the genesis block, so no work before the genesis time
    let mut e = env("not-yet", lim(), &[]);
    let s = e.hello(1, "p1", T0).unwrap();
    assert_eq!(e.work(&s, GENESIS - 1).err(), Some("not_ready"));
    assert_eq!(e.work(&s, 0).err(), Some("not_ready"));
    assert!(e.work(&s, GENESIS).is_ok());
    assert!(e.work(&s, T0).is_ok());
}

#[test]
fn a_share_is_counted_once_and_a_low_one_not_at_all() {
    let mut e = env("shares", lim(), &[]);
    let s = e.hello(1, "p1", T0).unwrap();
    let w = e.work(&s, T0).unwrap();
    let good = nonce(&e.p, &w, Kind::Share, 0);
    assert_eq!(e.share(&s, &w.job, good, T0), Ok(false));
    assert_eq!(e.share(&s, &w.job, good, T0), Err("duplicate"));
    let low = nonce(&e.p, &w, Kind::Low, 0);
    assert_eq!(e.share(&s, &w.job, low, T0), Err("low_share"));
    assert_eq!(
        e.share(&s, &w.job, low, T0),
        Err("duplicate"),
        "a low nonce is not handed in twice either"
    );
    // a job of another session, or a job that is no job, is not current
    let s2 = e.hello(2, "p2", T0).unwrap();
    let other = nonce(&e.p, &w, Kind::Share, good + 1);
    assert_eq!(e.share(&s2, &w.job, other, T0), Err("old_job"));
    assert_eq!(e.share(&s, "zz.x", other, T0), Err("old_job"));
    assert_eq!(e.share("nobody", &w.job, other, T0), Err("no_session"));
    assert_eq!(e.window(T0), vec![(addr(1), 1)]);
    assert_eq!(e.pool.status(T0, true).shares, 1);
}

#[test]
fn the_last_three_templates_of_the_tip_stay_current_and_a_new_tip_ends_them_all() {
    let mut e = env("stale", lim(), &[]);
    let s = e.hello(1, "p1", T0).unwrap();
    let jobs: Vec<Work> = (0..4).map(|k| e.work(&s, T0 + 15 * k).unwrap()).collect();
    assert_eq!(
        jobs.iter()
            .map(|w| w.job.clone())
            .collect::<std::collections::HashSet<_>>()
            .len(),
        4,
        "a new template every 15 seconds"
    );
    let now = T0 + 45;
    let n0 = nonce(&e.p, &jobs[0], Kind::Share, 0);
    assert_eq!(
        e.share(&s, &jobs[0].job, n0, now),
        Err("old_job"),
        "the fourth template back is old"
    );
    let n1 = nonce(&e.p, &jobs[1], Kind::Share, 0);
    assert_eq!(e.share(&s, &jobs[1].job, n1, now), Ok(false));
    // a block moves the tip: no job of the old tip counts from then on
    let b = nonce(&e.p, &jobs[3], Kind::Block, 0);
    assert_eq!(e.share(&s, &jobs[3].job, b, now), Ok(true));
    let n2 = nonce(&e.p, &jobs[2], Kind::Share, 0);
    assert_eq!(e.share(&s, &jobs[2].job, n2, now), Err("old_job"));
    assert_eq!(
        e.share(&s, &jobs[3].job, b, now),
        Err("old_job"),
        "the block's own share is not counted again"
    );
    assert_eq!(e.window(now), vec![(addr(1), 2)]);
}

#[test]
fn a_pool_held_back_keeps_its_jobs_good_until_the_tip_moves_and_its_window_counting() {
    let mut e = env("held-back", lim(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    let b = e.hello(2, "p2", T0).unwrap();
    let old = e.work(&a, T0).unwrap();
    let last = e.work(&b, T0 + 15).unwrap();
    e.pool.behind = true;
    for t in T0 + 16..T0 + 200 {
        e.ended(t); // the pool's tick
    }
    assert_eq!(e.work(&a, T0 + 200).err(), Some("not_ready"));
    // both jobs still count, and the shares are in the window as at any other time
    let n = nonce(&e.p, &old, Kind::Share, 0);
    assert_eq!(e.share(&a, &old.job, n, T0 + 200), Ok(false));
    assert_eq!(e.share(&a, &old.job, n, T0 + 201), Err("duplicate"));
    let n = nonce(&e.p, &last, Kind::Share, 0);
    assert_eq!(e.share(&b, &last.job, n, T0 + 201), Ok(false));
    let mut both = vec![(addr(1), 1), (addr(2), 1)];
    both.sort();
    assert_eq!(e.window(T0 + 201), both);
    // in step again: new work at once, and its block pays the shares that came meanwhile
    e.pool.behind = false;
    let new = e.work(&a, T0 + 202).unwrap();
    assert!(new.job != old.job && new.job.split('.').next() != last.job.split('.').next());
    e.pool.behind = true;
    let n = nonce(&e.p, &new, Kind::Block, 0);
    assert_eq!(e.share(&a, &new.job, n, T0 + 300), Ok(true), "a block on earlier work is offered");
    let split: Vec<(Addr, usize)> = e.tip_split().iter().map(|s| (s.0, s.1 as usize)).collect();
    assert_eq!(split, both);
    // the tip has moved: the earlier work is old, held back or not
    let n = nonce(&e.p, &last, Kind::Share, n + 1);
    assert_eq!(e.share(&b, &last.job, n, T0 + 301), Err("old_job"));
    assert_eq!(e.work(&a, T0 + 301).err(), Some("not_ready"));
    e.pool.behind = false;
    assert_eq!(e.work(&a, T0 + 301).unwrap().height, new.height + 1);
}

#[test]
fn twenty_low_shares_in_ten_minutes_end_the_sessions_of_the_peer_and_never_bar_the_address() {
    let mut e = env("low", lim(), &[]);
    let s = e.hello(1, "p1", T0).unwrap();
    let s_same_peer = e.hello(2, "p1", T0).unwrap();
    let s_other_peer = e.hello(3, "p2", T0).unwrap();
    let w = e.work(&s, T0).unwrap();
    let mut n = 0;
    for k in 0..20 {
        n = nonce(&e.p, &w, Kind::Low, n);
        let r = e.share(&s, &w.job, n, T0 + k);
        assert_eq!(r, Err("low_share"), "share {k}");
        n += 1;
    }
    assert_eq!(e.work(&s, T0 + 20).err(), Some("no_session"));
    assert_eq!(e.work(&s_same_peer, T0 + 20).err(), Some("no_session"));
    assert!(e.work(&s_other_peer, T0 + 20).is_ok());
    assert_eq!(e.hello(1, "p1", T0 + 21), Err("not_allowed"), "the peer is barred");
    assert!(e.hello(1, "p9", T0 + 21).is_ok(), "the address is not");
    assert!(
        e.hello(4, "p1", T0 + 20 + 600).is_ok(),
        "the bar ends after ten minutes"
    );
}

// ---------------------------------------------------------------- the window and the split

#[test]
fn the_window_keeps_the_last_shares_and_survives_a_restart() {
    let small = PoolLimits { window: 4, ..lim() };
    let mut e = env("window", small.clone(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    let b = e.hello(2, "p2", T0).unwrap();
    let wa = e.work(&a, T0).unwrap();
    let wb = e.work(&b, T0).unwrap();
    let (mut na, mut nb) = (0, 0);
    for _ in 0..3 {
        na = nonce(&e.p, &wa, Kind::Share, na);
        assert_eq!(e.share(&a, &wa.job, na, T0), Ok(false));
        na += 1;
    }
    for k in 0..3 {
        nb = nonce(&e.p, &wb, Kind::Share, nb);
        assert_eq!(e.share(&b, &wb.job, nb, T0 + 1 + k), Ok(false));
        nb += 1;
    }
    assert_eq!(
        e.window(T0 + 4),
        vec![(addr(1), 1), (addr(2), 3)],
        "only the last 4 shares"
    );
    e.restart(small);
    assert_eq!(
        e.window(T0 + 4),
        vec![(addr(1), 1), (addr(2), 3)],
        "the same after a restart"
    );
}

#[test]
fn a_found_block_pays_the_window_by_share_counts_and_is_counted_once() {
    let mut e = env("split", lim(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    let b = e.hello(2, "p2", T0).unwrap();
    for k in 0..3 {
        let w = e.work(&a, T0).unwrap();
        let n = nonce(&e.p, &w, Kind::Share, k * 1000);
        assert_eq!(e.share(&a, &w.job, n, T0), Ok(false));
    }
    assert_eq!(e.mine(&b, Kind::Share, T0).0, Ok(false));
    // a template made after those shares carries them; the share that is the block comes after
    let (r, job, n) = e.mine(&b, Kind::Block, T0 + 15);
    assert_eq!(r, Ok(true));
    let mut want = vec![(addr(1), 3), (addr(2), 1)];
    want.sort();
    assert_eq!(
        e.tip_split(),
        want,
        "the members and weights of the block are the counts of the window"
    );
    assert_eq!(e.core.tip.height, e.p.genesis_height + 1);
    assert_eq!(e.share(&b, &job, n, T0 + 15), Err("old_job"));
    assert_eq!(e.pool.blocks_found, 1);
    assert_eq!(e.pool.status(T0 + 15, true).blocks_found, 1);
    let st = e.pool.status(T0 + 15, true);
    let sum: f64 = st.rates.iter().map(|r| r.1).sum();
    assert!((sum - st.hashrate).abs() <= st.hashrate * 1e-9, "each miner's speed adds up to the pool's");
    assert!(e.pool.status(T0 + 15, false).rates.is_empty(), "the plain status does not split per miner");
    let ev = e.pool.tick(&mut e.core, T0 + 16, true).unwrap();
    assert_eq!(ev.iter().filter(|x| x["kind"] == "block").count(), 1);
    assert_eq!(
        e.window(T0 + 16),
        vec![(addr(1), 3), (addr(2), 2)],
        "the block's share is a share too"
    );
    e.restart(lim());
    assert_eq!(e.pool.blocks_found, 1, "the count of found blocks survives a restart");
}

#[test]
fn newcomers_come_in_oldest_first_and_a_full_split_keeps_the_largest_counts() {
    let mut e = env("newcomers", lim(), &["MAX_NEW_MEMBERS=1", "MAX_SPLIT=1"]);
    let a = e.hello(1, "p1", T0).unwrap();
    let b = e.hello(2, "p2", T0).unwrap();
    assert_eq!(e.mine(&a, Kind::Share, T0).0, Ok(false));
    for k in 0..2 {
        let w = e.work(&b, T0).unwrap();
        let n = nonce(&e.p, &w, Kind::Share, k * 1000);
        assert_eq!(e.share(&b, &w.job, n, T0), Ok(false));
    }
    // both are new to the chain: one may come in, the one whose first share is oldest
    assert_eq!(e.mine(&b, Kind::Block, T0 + 15).0, Ok(true));
    assert_eq!(e.tip_split(), vec![(addr(1), 1)]);
    assert!(e.core.knows(&addr(1)));
    // a is known now and b may come in, but one member is all a split holds: the larger count
    assert_eq!(e.mine(&a, Kind::Block, T0 + 45).0, Ok(true));
    assert_eq!(e.tip_split(), vec![(addr(2), 3)]);
}

#[test]
fn an_empty_window_makes_an_empty_split() {
    let mut e = env("empty", lim(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    assert_eq!(e.mine(&a, Kind::Block, T0).0, Ok(true));
    assert_eq!(e.tip_split(), vec![], "the block pays the operator, its miner");
}

#[test]
fn two_sessions_of_one_address_are_one_member_of_the_split() {
    let mut e = env("one-member", lim(), &[]);
    let a1 = e.hello(1, "p1", T0).unwrap();
    let a2 = e.hello(1, "p2", T0).unwrap();
    let b = e.hello(2, "p3", T0).unwrap();
    assert_ne!(a1, a2);
    for s in [&a1, &a2, &b] {
        assert_eq!(e.mine(s, Kind::Share, T0).0, Ok(false));
    }
    assert_eq!(e.mine(&b, Kind::Block, T0 + 15).0, Ok(true));
    let mut want = vec![(addr(1), 2), (addr(2), 1)];
    want.sort();
    assert_eq!(e.tip_split(), want);
}

#[test]
fn a_weight_in_the_split_is_at_most_max_weight() {
    let mut e = env("max-weight", lim(), &["MAX_WEIGHT=2"]);
    let a = e.hello(1, "p1", T0).unwrap();
    let b = e.hello(2, "p2", T0).unwrap();
    for k in 0..3 {
        let w = e.work(&a, T0).unwrap();
        let n = nonce(&e.p, &w, Kind::Share, k * 1000);
        assert_eq!(e.share(&a, &w.job, n, T0), Ok(false));
    }
    assert_eq!(e.mine(&b, Kind::Share, T0).0, Ok(false));
    assert_eq!(e.mine(&b, Kind::Block, T0 + 15).0, Ok(true));
    let mut want = vec![(addr(1), 2), (addr(2), 1)];
    want.sort();
    assert_eq!(e.tip_split(), want, "three shares weigh two");
}

#[test]
fn equal_counts_in_a_full_split_go_to_the_older_first_share_known_or_not() {
    // the operator is wallet 9: a block of an empty split pays it, so it is known to the chain
    let mut e = env_of("tie", lim(), &["MAX_NEW_MEMBERS=1", "MAX_SPLIT=1"], addr(9));
    let a = e.hello(1, "p1", T0).unwrap();
    let op = e.hello(9, "p9", T0).unwrap();
    assert_eq!(e.mine(&a, Kind::Block, T0).0, Ok(true));
    assert_eq!(e.tip_split(), vec![]);
    assert!(e.core.knows(&addr(9)) && !e.core.knows(&addr(1)));
    // a's first share (the block's) is older than the operator's; one share each
    assert_eq!(e.mine(&op, Kind::Share, T0 + 15).0, Ok(false));
    assert_eq!(e.mine(&a, Kind::Block, T0 + 30).0, Ok(true));
    assert_eq!(e.tip_split(), vec![(addr(1), 1)]);
}

// ---------------------------------------------------------------- sign-ins

#[test]
fn sign_ins_are_bounded_per_peer_per_minute_per_address_and_in_all() {
    // two a minute from one peer address
    let mut e = env("signins", PoolLimits::default(), &[]);
    assert!(e.hello(1, "p1", T0).is_ok());
    assert!(e.hello(2, "p1", T0).is_ok());
    assert_eq!(e.hello(3, "p1", T0 + 59), Err("too_many"));
    assert!(e.hello(3, "p1", T0 + 60).is_ok());
    drop(e);
    // a peer address holds at most so many sessions
    let mut e = env(
        "per-peer",
        PoolLimits {
            sessions_per_peer: 3,
            ..lim()
        },
        &[],
    );
    for i in 1..=3 {
        assert!(e.hello(i, "p1", T0).is_ok());
    }
    assert_eq!(e.hello(4, "p1", T0), Err("busy"));
    assert!(e.hello(4, "p2", T0).is_ok());
    drop(e);
    // an address holds four; a fifth sign-in replaces the one that asked for no work longest, once
    // that one has been silent for 90 seconds
    let mut e = env("per-addr", lim(), &[]);
    let mut ss = Vec::new();
    for k in 0..4 {
        ss.push(e.hello_until(1, &format!("q{k}"), T0, T0 + 3600 + k).unwrap());
    }
    for (k, s) in ss.iter().enumerate().skip(1) {
        assert!(e.work(s, T0 + 50 + k as u64).is_ok());
    }
    assert_eq!(e.hello_until(1, "q4", T0 + 89, T0 + 3604), Err("busy"));
    assert!(e.hello_until(1, "q4", T0 + 90, T0 + 3604).is_ok());
    assert_eq!(e.work(&ss[0], T0 + 90).err(), Some("no_session"));
    assert!(e.work(&ss[1], T0 + 90).is_ok());
    drop(e);
    // in all
    let mut e = env(
        "in-all",
        PoolLimits {
            sessions_max: 3,
            ..lim()
        },
        &[],
    );
    for i in 1..=3 {
        assert!(e.hello(i, &format!("p{i}"), T0).is_ok());
    }
    assert_eq!(e.hello(4, "p4", T0 + 1), Err("busy"));
    assert_eq!(e.pool.status(T0 + 1, true).sessions, 3);
}

#[test]
fn a_session_ends_an_hour_after_its_last_accepted_share_whatever_work_it_asks_for() {
    let mut e = env("idle", lim(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    let b = e.hello(2, "p2", T0).unwrap();
    assert_eq!(e.mine(&a, Kind::Share, T0 + 1000).0, Ok(false));
    for t in (0..3600).step_by(300) {
        assert!(e.work(&b, T0 + t).is_ok());
    }
    assert_eq!(e.work(&b, T0 + 3600).err(), Some("no_session"));
    assert!(e.work(&a, T0 + 3600).is_ok());
    assert_eq!(e.work(&a, T0 + 4600).err(), Some("no_session"));
    assert_eq!(e.window(T0 + 4600), vec![(addr(1), 1)], "its share stays in the window");
}

// ---------------------------------------------------------------- a full pool makes room

fn full() -> PoolLimits {
    PoolLimits {
        sessions_max: 3,
        ..lim()
    }
}

#[test]
fn a_full_pool_ends_the_oldest_session_that_never_had_a_share_the_earlier_sign_in_first() {
    let mut e = env("room", full(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    assert_eq!(e.mine(&a, Kind::Share, T0).0, Ok(false));
    let b = e.hello(2, "p2", T0 + 1).unwrap();
    let c = e.hello(3, "p3", T0 + 1).unwrap();
    assert!(e.work(&b, T0 + 500).is_ok(), "asking for work does not count as mining");
    assert_eq!(e.hello(4, "p4", T0 + 60), Err("busy"));
    assert_eq!(
        e.hello(4, "p4", T0 + 600),
        Err("busy"),
        "nobody is ten minutes old without a share"
    );
    let d = e.hello(4, "p4", T0 + 601).expect("room is made");
    assert_eq!(e.work(&b, T0 + 601).err(), Some("no_session"), "b signed in before c");
    assert!(e.work(&c, T0 + 601).is_ok());
    assert!(
        e.work(&a, T0 + 601).is_ok(),
        "a has a share: it is never ended for room"
    );
    assert_eq!(e.ended(T0 + 601), vec![(b.clone(), "pool_full".to_string())]);
    let f = e.hello(5, "p5", T0 + 601).unwrap();
    assert_eq!(e.work(&c, T0 + 601).err(), Some("no_session"));
    // d and f are new, a has a share: no room until d is ten minutes old
    assert_eq!(e.hello(6, "p6", T0 + 602), Err("busy"));
    assert_eq!(e.hello(6, "p6", T0 + 1200), Err("busy"));
    assert!(e.hello(6, "p6", T0 + 1201).is_ok());
    assert_eq!(e.work(&d, T0 + 1201).err(), Some("no_session"), "d signed in before f");
    assert!(e.work(&f, T0 + 1201).is_ok());
    assert!(e.work(&a, T0 + 1201).is_ok());
}

#[test]
fn a_session_with_an_accepted_share_is_never_ended_to_make_room() {
    let mut e = env("room-shares", full(), &[]);
    let ss: Vec<String> = (1..=3).map(|i| e.hello(i, &format!("p{i}"), T0).unwrap()).collect();
    for s in &ss {
        assert_eq!(e.mine(s, Kind::Share, T0 + 5).0, Ok(false));
    }
    for t in [700, 2000, 3604] {
        assert_eq!(e.hello(4, "p4", T0 + t), Err("busy"), "quiet for {t} seconds");
    }
    assert!(e.ended(T0 + 3604).is_empty());
    // an hour after its last accepted share a session ends, as before
    assert_eq!(e.ended(T0 + 3605).len(), 3);
    assert!(e.hello(4, "p4", T0 + 3605).is_ok());
    assert_eq!(e.window(T0 + 3605).len(), 3, "their shares stay");
}

#[test]
fn the_pool_refuses_when_every_session_without_a_share_has_one_being_checked() {
    let mut e = env("room-all-checked", full(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    assert_eq!(e.mine(&a, Kind::Share, T0).0, Ok(false));
    let b = e.hello(2, "p2", T0).unwrap();
    let c = e.hello(3, "p3", T0).unwrap();
    let mut pending = Vec::new();
    for s in [&b, &c] {
        let w = e.work(s, T0 + 700).unwrap();
        let n = nonce(&e.p, &w, Kind::Share, 0);
        pending.push(
            e.pool
                .share_begin(&mut e.core, s, &w.job, n, T0 + 700, true)
                .unwrap()
                .unwrap(),
        );
    }
    assert_eq!(e.hello(4, "p4", T0 + 700), Err("busy"));
    assert_eq!(e.hello(4, "p4", T0 + 701), Err("busy"));
    for p in pending {
        let h = pow::pow_hash_at(&e.p, &p.hdr, p.height);
        assert_eq!(
            e.pool
                .share_end(&mut e.core, p, h, T0 + 702)
                .unwrap()
                .map_err(|r| r.word),
            Ok(false)
        );
    }
    assert_eq!(e.hello(4, "p4", T0 + 702), Err("busy"), "now all have a share");
    assert!(e.ended(T0 + 702).is_empty());
}

#[test]
fn a_share_given_back_frees_its_session_to_be_ended_again() {
    let mut e = env(
        "room-undo",
        PoolLimits {
            sessions_max: 2,
            ..lim()
        },
        &[],
    );
    let a = e.hello(1, "p1", T0).unwrap();
    assert_eq!(e.mine(&a, Kind::Share, T0).0, Ok(false));
    let b = e.hello(2, "p2", T0).unwrap();
    let w = e.work(&b, T0 + 700).unwrap();
    let n = nonce(&e.p, &w, Kind::Share, 0);
    let p = e
        .pool
        .share_begin(&mut e.core, &b, &w.job, n, T0 + 700, true)
        .unwrap()
        .unwrap();
    assert_eq!(e.hello(3, "p3", T0 + 700), Err("busy"));
    e.pool.share_undo(&p);
    assert!(e.hello(3, "p3", T0 + 700).is_ok());
    assert_eq!(e.work(&b, T0 + 700).err(), Some("no_session"));
    assert!(e.work(&a, T0 + 700).is_ok());
}

#[test]
fn an_address_keeps_its_shares_when_one_of_its_sessions_ends_for_room_and_after_a_restart() {
    let mut e = env("room-window", full(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    for k in 0..2 {
        let w = e.work(&a, T0).unwrap();
        let n = nonce(&e.p, &w, Kind::Share, k * 1000);
        assert_eq!(e.share(&a, &w.job, n, T0), Ok(false));
    }
    let a2 = e.hello(1, "p2", T0 + 1).unwrap(); // the same address on another machine, no share yet
    let b = e.hello(2, "p3", T0 + 2).unwrap();
    assert_eq!(e.mine(&b, Kind::Share, T0 + 2).0, Ok(false));
    assert!(e.hello(3, "p4", T0 + 601).is_ok());
    assert_eq!(e.ended(T0 + 601), vec![(a2, "pool_full".to_string())]);
    let mut want = vec![(addr(1), 2), (addr(2), 1)];
    want.sort();
    assert_eq!(e.window(T0 + 601), want);
    e.restart(full());
    assert_eq!(e.window(T0 + 601), want, "the same after a restart");
    let c = e.hello(3, "p4", T0 + 615).unwrap();
    assert_eq!(e.mine(&c, Kind::Block, T0 + 615).0, Ok(true));
    let split: Vec<(Addr, u32)> = want.iter().map(|&(a, n)| (a, n as u32)).collect();
    assert_eq!(e.tip_split(), split, "and the next block pays them");
}

#[test]
fn a_full_pool_does_not_end_a_session_whose_share_is_being_checked() {
    let mut e = env("room-pending", full(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    let b = e.hello(2, "p2", T0 + 1).unwrap();
    let c = e.hello(3, "p3", T0 + 2).unwrap();
    let w = e.work(&a, T0 + 700).unwrap();
    let n = nonce(&e.p, &w, Kind::Share, 0);
    let pending = e
        .pool
        .share_begin(&mut e.core, &a, &w.job, n, T0 + 700, true)
        .unwrap()
        .unwrap();
    assert!(e.hello(4, "p4", T0 + 700).is_ok());
    let h = pow::pow_hash_at(&e.p, &pending.hdr, pending.height);
    assert_eq!(
        e.pool
            .share_end(&mut e.core, pending, h, T0 + 700)
            .unwrap()
            .map_err(|r| r.word),
        Ok(false),
        "a's share is counted"
    );
    assert!(e.work(&a, T0 + 700).is_ok());
    assert_eq!(e.window(T0 + 700), vec![(addr(1), 1)]);
    assert_eq!(
        e.work(&b, T0 + 700).err(),
        Some("no_session"),
        "b, silent longest of the rest, made the room"
    );
    assert!(e.work(&c, T0 + 700).is_ok());
}

// ---------------------------------------------------------------- /pool/stats numbers

fn stats(e: &mut Env, now: u64) -> goose_node::mine::poolstore::StatsRead {
    let (_, reader) = e.pool.stats_parts(now);
    reader.read(now, 200).unwrap()
}

#[test]
fn the_stats_count_shares_blocks_and_time_at_work_by_utc_day_and_survive_a_restart() {
    const DAY: u64 = 86_400;
    let long = PoolLimits {
        signin_ahead: 30 * DAY,
        session_idle: 30 * DAY,
        ..lim()
    };
    let mut e = env("stats", long.clone(), &[]);
    let a = e.hello_until(1, "p1", T0, T0 + 20 * DAY).unwrap();
    let b = e.hello_until(2, "p2", T0, T0 + 20 * DAY).unwrap();
    // miner 1: three shares 30 s apart (the first costs no time: the session just began)
    for k in 0..3u64 {
        let w = e.work(&a, T0 + 30 * k).unwrap();
        let n = nonce(&e.p, &w, Kind::Share, 0);
        assert_eq!(e.share(&a, &w.job, n, T0 + 30 * k), Ok(false));
    }
    // miner 2 finds a block
    assert_eq!(e.mine(&b, Kind::Block, T0 + 15).0, Ok(true));
    let s = stats(&mut e, T0 + 60);
    let one = s.miners.iter().find(|m| m.addr == addr(1)).unwrap();
    assert_eq!(
        (one.shares, one.blocks, one.active),
        ([3, 3, 3], [0, 0, 0], [60, 60, 60])
    );
    assert_eq!(one.last, T0 + 60);
    let two = s.miners.iter().find(|m| m.addr == addr(2)).unwrap();
    assert_eq!((two.shares, two.blocks), ([1, 1, 1], [1, 1, 1]));
    assert_eq!(
        (s.shares, s.blocks, s.miners_all, e.pool.blocks_found),
        ([4, 4, 4], [1, 1, 1], 2, 1)
    );
    // three days later: today has one share, the week and all time keep the rest
    let t = T0 + 3 * DAY;
    let w = e.work(&a, t).unwrap();
    let n = nonce(&e.p, &w, Kind::Share, 0);
    assert_eq!(e.share(&a, &w.job, n, t), Ok(false));
    let s = stats(&mut e, t);
    let one = s.miners.iter().find(|m| m.addr == addr(1)).unwrap();
    assert_eq!(
        (one.shares, one.active),
        ([1, 4, 4], [0, 60, 60]),
        "a long gap is no time at work"
    );
    // ten days later the old days are out of the week but not out of all time
    let t = T0 + 10 * DAY;
    let w = e.work(&a, t).unwrap();
    let n = nonce(&e.p, &w, Kind::Share, 0);
    assert_eq!(e.share(&a, &w.job, n, t), Ok(false));
    e.restart(long);
    let s = stats(&mut e, t);
    let one = s.miners.iter().find(|m| m.addr == addr(1)).unwrap();
    assert_eq!(one.shares, [1, 1, 5], "the same after a restart");
    assert_eq!(s.miners[0].addr, addr(1), "the miner with most shares first");
    assert_eq!((s.shares, s.blocks), ([1, 1, 6], [0, 0, 1]));
}

#[test]
fn two_sessions_of_one_address_count_their_time_at_work_once() {
    let mut e = env("stats-two", lim(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    let b = e.hello(1, "p2", T0).unwrap();
    for k in 0..3u64 {
        for s in [&a, &b] {
            let w = e.work(s, T0 + 30 * k).unwrap();
            let n = nonce(&e.p, &w, Kind::Share, 0);
            assert_eq!(e.share(s, &w.job, n, T0 + 30 * k), Ok(false));
        }
    }
    let s = stats(&mut e, T0 + 60);
    assert_eq!((s.miners[0].shares, s.miners[0].active), ([6, 6, 6], [60, 60, 60]));
}

#[test]
fn a_share_that_was_not_written_does_not_move_the_time_at_work() {
    let mut e = env("stats-unwritten", lim(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    assert_eq!(e.mine(&a, Kind::Share, T0).0, Ok(false));
    // another program holds the pool's file for writing
    let other = rusqlite::Connection::open(e.d.join("pool").join("pool.sqlite3")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (r, job, n) = e.mine(&a, Kind::Share, T0 + 50);
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(r, Err("busy"));
    assert_eq!(e.share(&a, &job, n, T0 + 60), Ok(false), "the same share handed in again");
    let s = stats(&mut e, T0 + 60);
    assert_eq!(s.miners[0].active, [60, 60, 60], "the whole gap since the last share that was written");
}

// ---------------------------------------------------------------- /pool/stats history (issue 130)

/// The whole answer of `GET /pool/stats` for the pool as it stands at `now`.
fn stats_json(e: &mut Env, now: u64) -> serde_json::Value {
    let (st, reader) = e.pool.stats_parts(now);
    let s = reader.read(now, 200).unwrap();
    goose_node::net::mining::stats_json(now, NAME, &st, &s)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn a_fresh_pool_answers_empty_lists_and_zeros() {
    let mut e = env("hist-fresh", lim(), &[]);
    let v = stats_json(&mut e, T0);
    let p = &v["pool"];
    assert_eq!(p["hours"], serde_json::json!([]));
    assert_eq!(p["recent_blocks"], serde_json::json!([]));
    assert_eq!(p["luck_24h"]["blocks"], 0);
    assert!(near(p["luck_24h"]["expected"].as_f64().unwrap(), 0.0));
    assert_eq!(p["paid_today"], serde_json::json!({"blocks": 0, "miners": 0}));
    assert_eq!(p["reward"], 0, "no template yet, so no reward is known");
    assert_eq!(p["miners_part"], 0);
    assert_eq!(p["vault"], serde_json::Value::Null, "no payout day seen yet");
    assert_eq!(v["miners"], serde_json::json!([]));
    // after the pool's first tick it knows the reward of the next block
    e.ended(T0);
    let v = stats_json(&mut e, T0);
    let r = e.p.max_supply / e.p.emission_k;
    assert_eq!(v["pool"]["reward"], r);
    assert_eq!(v["pool"]["miners_part"], (r - r / 100) / 5);
    assert_eq!(v["pool"]["dev_share"], true, "a goosecoin-3-test network pays the dev share");
}

#[test]
fn the_last_vault_note_is_served_and_survives_a_restart() {
    use goose_node::mine::poolstore::{PoolStore, VaultNote};
    let mut e = env("hist-vault", lim(), &[]);
    // a note made by an earlier run, written to the pool's file through a second handle
    let note = VaultNote {
        height: 240,
        time: T0 + 5,
        set_aside: 4_321,
    };
    PoolStore::open(&e.d.join("pool"), &e.p.chain_id(), lim().window)
        .unwrap()
        .put_vault_last(&note)
        .unwrap();
    e.restart(lim());
    let v = stats_json(&mut e, T0 + 10);
    assert_eq!(
        v["pool"]["vault"],
        serde_json::json!({"height": 240, "time": T0 + 5, "set_aside": 4_321})
    );
}

#[test]
fn the_stats_carry_the_hours_the_luck_the_recent_blocks_and_each_miners_cut() {
    let mut e = env("hist-full", lim(), &[]);
    let a = e.hello(1, "p1", T0).unwrap();
    let b = e.hello(2, "p2", T0).unwrap();
    // round 1: three shares of miner 1, one of miner 2, then miner 2's block (five shares in all)
    for k in 0..3u64 {
        assert_eq!(e.mine(&a, Kind::Share, T0 + 30 * k).0, Ok(false));
    }
    assert_eq!(e.mine(&b, Kind::Share, T0 + 90).0, Ok(false));
    assert_eq!(e.mine(&b, Kind::Block, T0 + 120).0, Ok(true));
    // round 2: one share and miner 1's block (two shares)
    assert_eq!(e.mine(&a, Kind::Share, T0 + 150).0, Ok(false));
    assert_eq!(e.mine(&a, Kind::Block, T0 + 180).0, Ok(true));
    let now = T0 + 200;
    let v = stats_json(&mut e, now);
    let p = &v["pool"];

    let hours = p["hours"].as_array().unwrap();
    assert_eq!(hours.len(), 1, "all the shares are in one UTC hour");
    let h = &hours[0];
    assert_eq!(h["t"], GENESIS, "the hour's start");
    assert_eq!(h["seconds"], now - GENESIS, "the hour so far");
    assert_eq!(h["blocks"], 2);
    assert!(h["work"].as_f64().unwrap() >= 7.0, "seven shares of at least a hash");
    let per_share = h["expected"].as_f64().unwrap() / 7.0;
    assert!(
        per_share > 0.0 && per_share <= 1.0,
        "a share is worth part of a block: {per_share}"
    );
    assert_eq!(p["luck_24h"]["blocks"], 2);
    assert!(near(
        p["luck_24h"]["expected"].as_f64().unwrap(),
        h["expected"].as_f64().unwrap()
    ));

    let recent = p["recent_blocks"].as_array().unwrap();
    assert_eq!(recent.len(), 2);
    assert_eq!(recent[0]["addr"], crate_hex(&addr(1)), "newest first");
    assert_eq!(recent[1]["addr"], crate_hex(&addr(2)));
    assert_eq!(
        (
            recent[0]["height"].as_u64().unwrap(),
            recent[1]["height"].as_u64().unwrap()
        ),
        (2, 1)
    );
    assert_eq!(recent[0]["time"], T0 + 180);
    assert!(
        near(recent[1]["effort"].as_f64().unwrap(), 5.0 * per_share),
        "round one: five shares"
    );
    assert!(
        near(recent[0]["effort"].as_f64().unwrap(), 2.0 * per_share),
        "round two starts again at zero"
    );

    let r1 = e.p.max_supply / e.p.emission_k;
    let r2 = (e.p.max_supply - r1) / e.p.emission_k;
    assert_eq!(
        (recent[1]["reward"].as_u64(), recent[0]["reward"].as_u64()),
        (Some(r1), Some(r2))
    );
    let part = |r: u64| (r - r / 100) / 5;
    assert_eq!(
        p["paid_today"],
        serde_json::json!({"blocks": 2, "miners": part(r1) + part(r2)})
    );
    let r3 = (e.p.max_supply - r1 - r2) / e.p.emission_k;
    assert_eq!(
        (p["reward"].as_u64(), p["miners_part"].as_u64()),
        (Some(r3), Some(part(r3)))
    );

    // the cuts of the listed miners: shares 5 (miner 1) and 2 (miner 2) in the window, weights clamped
    let cut = |i: u8| {
        v["miners"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["addr"] == crate_hex(&addr(i)))
            .unwrap()["cut"]
            .as_f64()
            .unwrap()
    };
    let (c1, c2) = (cut(1), cut(2));
    assert!(c1 >= c2 && c2 > 0.0, "{c1} {c2}");
    assert!(
        c1 + c2 <= 1.0 + 1e-3 && c1 + c2 >= 1.0 - 1e-3,
        "the cuts add up to one: {}",
        c1 + c2
    );

    // the same answer after a restart (the history is on disk)
    e.restart(lim());
    let w = stats_json(&mut e, now);
    assert_eq!(w["pool"]["hours"], p["hours"]);
    assert_eq!(w["pool"]["recent_blocks"], p["recent_blocks"]);
    assert_eq!(w["pool"]["paid_today"], p["paid_today"]);
}

#[test]
fn a_miner_outside_the_pay_split_has_no_cut() {
    let mut e = env("hist-cut", lim(), &["MAX_NEW_MEMBERS=1", "MAX_SPLIT=1"]);
    let a = e.hello(1, "p1", T0).unwrap();
    let b = e.hello(2, "p2", T0).unwrap();
    for k in 0..2u64 {
        assert_eq!(e.mine(&a, Kind::Share, T0 + 30 * k).0, Ok(false));
    }
    assert_eq!(e.mine(&b, Kind::Share, T0 + 60).0, Ok(false));
    let v = stats_json(&mut e, T0 + 70);
    let cut = |i: u8| {
        v["miners"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["addr"] == crate_hex(&addr(i)))
            .unwrap()["cut"]
            .clone()
    };
    assert_eq!(cut(1), 1.0, "the only miner of the split gets all of the miners' part");
    assert!(cut(2).is_null());
}

fn crate_hex(a: &Addr) -> String {
    a.iter().map(|b| format!("{b:02x}")).collect()
}
