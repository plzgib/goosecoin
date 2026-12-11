//! Fast wallet/own-node miner reaction (mining alone): found-block wake via Miner callback,
//! immediate tip-change job switch inside after_job without tip-lock deadlock, phase-aligned
//! genesis-time release, future-horizon pause and wall-clock rollback preflight, 1 s retry backoff
//! on template refusal and miner-tick panic, on_fast/want_fast panic isolation, and non-solo
//! (idle/pool) mode isolation.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::mine::member::Signin;
use goose_node::mine::{Miner, SoloMining};
use goose_node::net::guard::log;
use goose_node::net::jobs::{Class, CoreHooks, Jobs};
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::testnet::test_values;
use goose_node::Fault;
use goose_rules::bigint::U512;
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;

/// Serializes tests in this file so timing checks and global log-ring assertions never interfere.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock_test() -> MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn params() -> Arc<Params> {
    let tp = vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-tick-wake-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn opts(peers: Vec<String>, alone: bool, at: u64) -> Options {
    let real = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: alone,
        peers,
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone,
        discovery: false,
        start_sync: false,
        clock_offset: at as i64 - real as i64,
    }
}

fn mine_block(core: &mut Core, now: u64) -> Vec<u8> {
    let p = core.params.clone();
    let t = core.template([9u8; 32], &[], now, 0).unwrap();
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
    let mut blk = hdr;
    blk.extend_from_slice(&b);
    blk
}

fn count_log(needle: &str) -> usize {
    log::lines().iter().filter(|l| l.contains(needle)).count()
}

fn wait_until(limit: Duration, step: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if pred() {
            return true;
        }
        std::thread::sleep(step);
    }
    pred()
}

#[test]
fn found_block_wakes_core_without_one_second_tick() {
    let _g = lock_test();
    let d = dir("fast-mine");
    let core = Core::open(params(), &d, None, &[], U512::ZERO, Limits::default()).unwrap();
    let node = Node::new(core, NetLimits::default(), opts(vec![], true, GENESIS + 60), None).unwrap();
    node.set_mining(true, 2, Some([7u8; 32])).unwrap();
    assert!(node.solo_active());
    let t0 = Instant::now();
    node.start();

    let target_blocks: u64 = 20;
    // Budget covers slow Windows NTFS synchronous=FULL commits while still failing the 1 Hz tick (>= 19 s).
    // The mid-tick direct Miner::set_on_block -> Jobs::wake() proof lives in miner_on_block_wakes_jobs_mid_tick.
    wait_until(Duration::from_secs(6), Duration::from_millis(2), || {
        node.tip().height >= target_blocks
    });
    let elapsed = t0.elapsed();
    let n2 = node.clone();
    let (h, solo_found) = node
        .run(Class::Reads, move |c| {
            Ok((c.tip.height, n2.mining().solo.as_ref().map_or(0, |s| s.found)))
        })
        .unwrap();
    node.stop();
    let _ = std::fs::remove_dir_all(&d);

    assert!(h >= target_blocks, "expected >= {target_blocks} blocks, got {h}");
    assert_eq!(solo_found, h, "single-node solo chain count mismatch");
    assert!(
        elapsed < Duration::from_secs(5),
        "mining {target_blocks} easy blocks took {:?} (expected < 5 s without 1 Hz tick wait)",
        elapsed
    );
}

#[test]
fn miner_on_block_wakes_jobs_mid_tick() {
    let _g = lock_test();
    struct FastHooks {
        fast_calls: AtomicUsize,
        fast_at: Mutex<Option<Instant>>,
        armed: AtomicBool,
    }
    impl CoreHooks for FastHooks {
        fn on_tick(&self, _core: &mut Core) -> Result<(), Fault> {
            Ok(())
        }
        fn on_refresh(&self, _core: &mut Core) {}
        fn after_job(&self, _core: &mut Core) {}
        fn on_fault(&self, _f: &Fault) {}
        fn on_fast(&self, _core: &mut Core) -> Result<(), Fault> {
            self.fast_calls.fetch_add(1, Ordering::SeqCst);
            if self.armed.load(Ordering::SeqCst) {
                let mut g = self.fast_at.lock().unwrap();
                if g.is_none() {
                    *g = Some(Instant::now());
                }
            }
            Ok(())
        }
    }

    let d = dir("wake-mid");
    let p = params();
    let core = Core::open(p.clone(), &d, None, &[], U512::ZERO, Limits::default()).unwrap();
    let jobs = Arc::new(Jobs::new(NetLimits::default()));
    let hooks = Arc::new(FastHooks {
        fast_calls: AtomicUsize::new(0),
        fast_at: Mutex::new(None),
        armed: AtomicBool::new(false),
    });
    let (j, h) = (jobs.clone(), hooks.clone());
    let handle = std::thread::spawn(move || j.run(core, h));

    // Wait 200 ms so the initial tick has completed and the next 1 s tick is ~800 ms away.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(hooks.fast_calls.load(Ordering::SeqCst), 0, "want_fast is false so no idle on_fast");

    let miner = Miner::new(p);
    let j2 = jobs.clone();
    miner.set_on_block(Arc::new(move || j2.wake()));
    miner.set_threads(1);

    let mut hdr = vec![0u8; 194];
    hdr[2..10].copy_from_slice(&1u64.to_le_bytes());
    hooks.armed.store(true, Ordering::SeqCst);
    let t0 = Instant::now();
    // All-0xff target: the very first hash is a block; want_fast is false so only wake() runs on_fast.
    miner.set_job("j1".into(), &hdr, [0xffu8; 32], None);

    wait_until(Duration::from_millis(500), Duration::from_millis(1), || {
        hooks.fast_at.lock().unwrap().is_some()
    });
    let woke_at = *hooks.fast_at.lock().unwrap();
    let fast_calls = hooks.fast_calls.load(Ordering::SeqCst);
    miner.stop();
    jobs.stop();
    handle.join().unwrap();
    let _ = std::fs::remove_dir_all(&d);

    let delay = woke_at.expect("on_fast did not run after found block").saturating_duration_since(t0);
    assert!(fast_calls >= 1, "expected >= 1 on_fast call");
    assert!(delay < Duration::from_millis(400), "found-block wake took {:?} (expected < 400 ms)", delay);
}

#[test]
fn tip_change_updates_solo_job_in_after_job_without_deadlock() {
    let _g = lock_test();
    let (d_node, d_ext) = (dir("tip-node"), dir("tip-ext"));
    let p = params();
    let now = GENESIS + 60;
    let mut ext_core = Core::open(p.clone(), &d_ext, None, &[], U512::ZERO, Limits::default()).unwrap();

    // Pre-mine 5 sequential peer blocks to sample distinct phases of the 50 ms on_fast loop.
    let mut blocks = Vec::new();
    for i in 0..5u64 {
        let b = mine_block(&mut ext_core, now + i);
        let id = ext_core.bid(&b);
        assert_eq!(ext_core.offer_block(&None, &b, now + i).unwrap().status, "accepted");
        blocks.push((b, id, now + i));
    }

    // Use alone=false with a mocked peer claim so in_step() -> behind_peers() -> self.tip() runs
    // inside after_job(); forgetting to drop the tip write lock before solo_tick would deadlock.
    let peer = "http://127.0.0.1:9".to_string();
    let core = Core::open(p, &d_node, None, &[], U512::ZERO, Limits::default()).unwrap();
    let node = Node::new(core, NetLimits::default(), opts(vec![peer.clone()], false, now + 10), None).unwrap();
    node.heard();
    let mono = node.peers.mono();
    node.peers.with(&peer, |pr| {
        pr.connected = true;
        pr.last_ok = Some(mono);
        pr.claim = Some((1, U512::from_u64(1)));
    });
    node.set_mining(true, 1, Some([7u8; 32])).unwrap();
    node.mining().miner.as_ref().unwrap().set_threads(0);
    node.start();

    let gen_id = node.tip().id;
    assert!(wait_until(Duration::from_secs(2), Duration::from_millis(5), || {
        node.mining().solo.as_ref().and_then(|s| s.tip_id()) == Some(gen_id)
    }));

    for (idx, (blk, blk_id, bnow)) in blocks.into_iter().enumerate() {
        std::thread::sleep(Duration::from_millis(13));
        let t0 = Instant::now();
        let res = node.run(Class::Blocks, move |c| c.offer_block(&None, &blk, bnow)).unwrap();
        assert_eq!(res.status, "accepted", "block {} was not accepted", idx + 1);
        // Core-thread barrier: runs after after_job(). On fast disks (< 50 ms commit), removing the
        // after_job solo_tick call leaves tip_id stale here; 500 ms ceiling tolerates slow Windows CI.
        node.run(Class::Control, |_| Ok(())).unwrap();
        let delay = t0.elapsed();
        let got_tip = node.mining().solo.as_ref().and_then(|s| s.tip_id());
        assert_eq!(got_tip, Some(blk_id), "solo miner did not switch to peer tip {} (elapsed {:?})", idx + 1, delay);
        assert!(delay < Duration::from_millis(500), "tip-change {} took {:?} (expected < 500 ms)", idx + 1, delay);
    }

    let final_h = node.tip().height;
    node.stop();
    let _ = std::fs::remove_dir_all(&d_node);
    let _ = std::fs::remove_dir_all(&d_ext);
    assert_eq!(final_h, 5, "expected all 5 injected peer blocks accepted");
}

#[test]
fn genesis_time_release_starts_solo_job_quickly() {
    let _g = lock_test();
    let d = dir("genesis-release");
    // Open SQLite before aligning the wall-clock phase so disk I/O does not skew the .50 s start.
    let core = Core::open(params(), &d, None, &[], U512::ZERO, Limits::default()).unwrap();

    // Align node start to ~0.50 s within the second so on_tick fires at ~.50 s while node.clock.now()
    // crosses GENESIS at ~.00 s (~500 ms before the next on_tick); without 50 ms on_fast, delay is ~500 ms.
    loop {
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().subsec_millis();
        if (460..=540).contains(&ms) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let node = Node::new(core, NetLimits::default(), opts(vec![], true, GENESIS - 2), None).unwrap();
    node.set_mining(true, 1, Some([7u8; 32])).unwrap();
    node.mining().miner.as_ref().unwrap().set_threads(0);
    node.start();

    let gen_id = node.tip().id;
    assert_eq!(node.mining().solo.as_ref().and_then(|s| s.tip_id()), None);

    assert!(wait_until(Duration::from_secs(3), Duration::from_millis(2), || {
        node.clock.now() >= GENESIS
    }));
    let t0 = Instant::now();
    wait_until(Duration::from_secs(2), Duration::from_millis(2), || {
        node.mining().solo.as_ref().and_then(|s| s.tip_id()) == Some(gen_id)
    });
    let delay = t0.elapsed();
    let got = node.mining().solo.as_ref().and_then(|s| s.tip_id());
    node.stop();
    let _ = std::fs::remove_dir_all(&d);

    assert_eq!(got, Some(gen_id));
    assert!(delay < Duration::from_millis(250), "genesis release took {:?} (expected < 250 ms)", delay);
}

#[test]
fn template_failure_backs_off_at_least_one_second() {
    let _g = lock_test();
    let (d_node, d_ext) = (dir("tpl-backoff"), dir("tpl-backoff-ext"));
    let p = params();
    let now = GENESIS + 60;

    let mut ext_core = Core::open(p.clone(), &d_ext, None, &[], U512::ZERO, Limits::default()).unwrap();
    let blk1 = mine_block(&mut ext_core, now);
    let blk1_id = ext_core.bid(&blk1);
    assert_eq!(ext_core.offer_block(&None, &blk1, now).unwrap().status, "accepted");
    let blk2 = mine_block(&mut ext_core, now + 1);
    let blk2_id = ext_core.bid(&blk2);
    assert_eq!(ext_core.offer_block(&None, &blk2, now + 1).unwrap().status, "accepted");

    let core = Core::open(p, &d_node, None, &[], U512::ZERO, Limits::default()).unwrap();
    let node = Node::new(core, NetLimits::default(), opts(vec![], true, now + 2), None).unwrap();
    node.set_mining(true, 1, Some([7u8; 32])).unwrap();
    node.mining().miner.as_ref().unwrap().set_threads(0);
    // Reserved address triggers Template::refused("E_MINER") -> `no template: E_MINER`.
    node.mining().solo.as_mut().unwrap().address = [0u8; 32];

    let needle = "no template: E_MINER";
    let base = count_log(needle);
    node.start();

    assert!(wait_until(Duration::from_secs(2), Duration::from_millis(5), || {
        count_log(needle).saturating_sub(base) >= 1
    }));
    let t_first = Instant::now();

    // Inject a tip change during backoff: after_job must also respect the 1 s retry backoff.
    std::thread::sleep(Duration::from_millis(250));
    assert_eq!(node.run(Class::Blocks, move |c| c.offer_block(&None, &blk1, now)).unwrap().status, "accepted");
    node.run(Class::Control, |_| Ok(())).unwrap();

    // Without the 1 s backoff, 50 ms on_fast logs ~14 times within 700 ms; with backoff it logs once.
    while t_first.elapsed() < Duration::from_millis(700) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let c_700 = count_log(needle).saturating_sub(base);
    assert_eq!(c_700, 1, "expected 1 `{needle}` within 700 ms (1 s backoff), got {c_700}");

    assert!(wait_until(Duration::from_millis(1600), Duration::from_millis(10), || {
        count_log(needle).saturating_sub(base) >= 2
    }));
    let dt_retry = t_first.elapsed();
    let c_retry = count_log(needle).saturating_sub(base);
    assert!(dt_retry >= Duration::from_millis(900), "second attempt too early ({:?})", dt_retry);
    assert!(c_retry <= 2, "expected <= 2 attempts by {:?}, got {c_retry}", dt_retry);

    // Restore valid address and confirm recovery and fast tip-change switch.
    node.mining().solo.as_mut().unwrap().address = [7u8; 32];
    assert!(wait_until(Duration::from_secs(2), Duration::from_millis(10), || {
        node.mining().solo.as_ref().and_then(|s| s.tip_id()) == Some(blk1_id)
    }));

    let t_tip = Instant::now();
    assert_eq!(node.run(Class::Blocks, move |c| c.offer_block(&None, &blk2, now + 1)).unwrap().status, "accepted");
    node.run(Class::Control, |_| Ok(())).unwrap();
    let tip_delay = t_tip.elapsed();
    let got2 = node.mining().solo.as_ref().and_then(|s| s.tip_id());

    node.stop();
    let _ = std::fs::remove_dir_all(&d_node);
    let _ = std::fs::remove_dir_all(&d_ext);

    assert_eq!(got2, Some(blk2_id), "normal tip-change switch failed after recovery");
    assert!(tip_delay < Duration::from_millis(500), "post-recovery tip-change took {:?}", tip_delay);
}

#[test]
fn solo_panic_backs_off_at_least_one_second() {
    let _g = lock_test();
    let (d_node, d_ext) = (dir("solo-panic-backoff"), dir("solo-panic-ext"));
    let p = params();
    let now = GENESIS + 60;

    let mut ext_core = Core::open(p.clone(), &d_ext, None, &[], U512::ZERO, Limits::default()).unwrap();
    let blk1 = mine_block(&mut ext_core, now);

    let peer = "http://127.0.0.1:9".to_string();
    let core = Core::open(p, &d_node, None, &[], U512::ZERO, Limits::default()).unwrap();
    let node = Node::new(core, NetLimits::default(), opts(vec![peer.clone()], false, now + 2), None).unwrap();
    node.heard();
    node.set_mining(true, 1, Some([7u8; 32])).unwrap();
    node.mining().miner.as_ref().unwrap().set_threads(0);

    // Poison peers mutex so in_step() -> behind_peers() panics inside solo_tick().
    let _ = catch_unwind(AssertUnwindSafe(|| {
        node.peers.with(&peer, |_| panic!("synthetic solo_tick panic"));
    }));

    let needle = "the mining part failed in its tick";
    let base = count_log(needle);
    node.start();

    assert!(wait_until(Duration::from_secs(2), Duration::from_millis(5), || {
        count_log(needle).saturating_sub(base) >= 1
    }));
    let t_first = Instant::now();

    std::thread::sleep(Duration::from_millis(250));
    assert_eq!(node.run(Class::Blocks, move |c| c.offer_block(&None, &blk1, now)).unwrap().status, "accepted");
    node.run(Class::Control, |_| Ok(())).unwrap();

    while t_first.elapsed() < Duration::from_millis(700) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let c_700 = count_log(needle).saturating_sub(base);
    assert_eq!(c_700, 1, "expected 1 `{needle}` within 700 ms (1 s backoff), got {c_700}");

    assert!(wait_until(Duration::from_millis(1600), Duration::from_millis(10), || {
        count_log(needle).saturating_sub(base) >= 2
    }));
    let dt_retry = t_first.elapsed();
    let c_retry = count_log(needle).saturating_sub(base);
    let h = node.run(Class::Reads, |c| Ok(c.tip.height)).unwrap();

    node.stop();
    let _ = std::fs::remove_dir_all(&d_node);
    let _ = std::fs::remove_dir_all(&d_ext);

    assert_eq!(h, 1, "core thread should remain alive and serve reads after solo_tick panic");
    assert!(dt_retry >= Duration::from_millis(900), "second panic retry too early ({:?})", dt_retry);
    assert!(c_retry <= 2, "expected <= 2 panic retries by {:?}, got {c_retry}", dt_retry);
}

#[test]
fn future_limit_pauses_solo_mining_and_rollback_skips_held_and_too_far() {
    let _g = lock_test();
    let d = dir("future-horizon");
    let p = params();
    let lim = Limits {
        future_limit: 2,
        future_keep: 10,
        ..Limits::default()
    };
    let mut core = Core::open(p.clone(), &d, None, &[], U512::ZERO, lim).unwrap();
    let miner = Arc::new(Miner::new(p.clone()));
    miner.set_threads(1);
    let mut solo = SoloMining::new(miner.clone(), [7u8; 32]);

    // 1. At frozen `now`, the wallet/own-node miner advances height 1 (t=now), 2 (t=now+1),
    //    3 (t=now+2), then pauses instead of building a t=now+3 template that Core would only hold.
    let now = GENESIS + 60;
    let base_err = count_log("the core did not take our own block");
    assert!(wait_until(Duration::from_secs(5), Duration::from_millis(2), || {
        solo.tick(&mut core, now, true).unwrap();
        core.tip.height >= 3
    }));
    assert_eq!(core.tip.height, 3);
    assert_eq!(core.tip.time, now + 2);
    assert_eq!(solo.found, 3);
    assert!(core.held.is_empty(), "must not place own blocks in core.held");

    // Repeated ticks at the same `now` must stay paused with zero held blocks or errors.
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(5));
        let out = solo.tick(&mut core, now, true).unwrap();
        assert!(out.is_empty(), "expected no offers while paused at future_limit, got {out:?}");
    }
    assert_eq!(core.tip.height, 3);
    assert!(core.held.is_empty());
    assert_eq!(count_log("the core did not take our own block").saturating_sub(base_err), 0);

    // Advancing `now` by 1 s unlocks height 4 immediately.
    assert!(wait_until(Duration::from_secs(5), Duration::from_millis(2), || {
        solo.tick(&mut core, now + 1, true).unwrap();
        core.tip.height >= 4
    }));
    assert_eq!(core.tip.height, 4);
    assert_eq!(solo.found, 4);
    assert!(core.held.is_empty());

    miner.stop();

    // 2. Wall-clock rollback after a block is queued in Miner: preflight must drop it before
    //    Core::offer_block for both future_limit < rollback <= future_keep ("held") and
    //    rollback > future_keep ("too_far"). Use a fresh Miner per case and stop() (which joins
    //    workers) before rolling back so no retired worker can enqueue a late block.
    for (now_hi, rollback) in [(GENESIS + 200, 5u64), (GENESIS + 240, 20u64)] {
        let m = Arc::new(Miner::new(p.clone()));
        let saw = Arc::new(AtomicBool::new(false));
        let s = saw.clone();
        m.set_on_block(Arc::new(move || s.store(true, Ordering::SeqCst)));
        let mut s_mine = SoloMining::new(m.clone(), [7u8; 32]);
        s_mine.tick(&mut core, now_hi, true).unwrap();
        m.set_threads(1);
        assert!(wait_until(Duration::from_secs(5), Duration::from_millis(1), || {
            saw.load(Ordering::SeqCst)
        }));
        m.stop();
        let out = s_mine.tick(&mut core, now_hi - rollback, true).unwrap();
        assert!(out.is_empty(), "rollback {rollback} s should skip offering future block, got {out:?}");
        assert!(core.held.is_empty(), "rollback {rollback} s must not populate core.held");
        assert_eq!(core.tip.height, 4);
        assert_eq!(s_mine.found, 0);
    }

    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(count_log("the core did not take our own block").saturating_sub(base_err), 0);
}

fn fast_hook_panic(panic_in: &'static str) {
    struct PanicHook {
        panic_in: &'static str,
        faults: Mutex<Vec<String>>,
    }
    impl CoreHooks for PanicHook {
        fn on_tick(&self, _core: &mut Core) -> Result<(), Fault> {
            Ok(())
        }
        fn on_fast(&self, _core: &mut Core) -> Result<(), Fault> {
            if self.panic_in == "on_fast" {
                panic!("on_fast hook");
            }
            Ok(())
        }
        fn want_fast(&self) -> bool {
            if self.panic_in == "want_fast" {
                panic!("want_fast hook");
            }
            true
        }
        fn on_refresh(&self, _core: &mut Core) {}
        fn after_job(&self, _core: &mut Core) {}
        fn on_fault(&self, f: &Fault) {
            self.faults.lock().unwrap().push(f.0.clone());
        }
    }

    let d = dir(&format!("panic-{panic_in}"));
    let core = Core::open(params(), &d, None, &[], U512::ZERO, Limits::default()).unwrap();
    let jobs = Arc::new(Jobs::new(NetLimits::default()));
    let hooks = Arc::new(PanicHook { panic_in, faults: Mutex::new(vec![]) });
    let (j, h) = (jobs.clone(), hooks.clone());
    let t = std::thread::spawn(move || j.run(core, h));

    assert!(wait_until(Duration::from_secs(5), Duration::from_millis(10), || {
        !hooks.faults.lock().unwrap().is_empty()
    }));
    assert!(hooks.faults.lock().unwrap().iter().any(|f| f.contains("hook")));
    assert_eq!(jobs.call(Class::Reads, 5.0, |c| Ok(c.tip.height)).unwrap(), 0);
    jobs.stop();
    t.join().expect("core thread survived hook panic");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn on_fast_panic_is_a_fault_and_core_thread_lives() {
    let _g = lock_test();
    fast_hook_panic("on_fast");
}

#[test]
fn want_fast_panic_is_a_fault_and_core_thread_lives() {
    let _g = lock_test();
    fast_hook_panic("want_fast");
}

#[test]
fn non_solo_modes_keep_fast_poll_disabled() {
    let _g = lock_test();
    let d = dir("non-solo");
    let p = params();
    let now = GENESIS + 60;
    let core = Core::open(p, &d, None, &[], U512::ZERO, Limits::default()).unwrap();
    let node = Node::new(core, NetLimits::default(), opts(vec![], true, now), None).unwrap();

    assert!(!node.solo_active());
    node.serve_pool([5u8; 32], &d.join("pool"), "testpool").unwrap();
    assert!(!node.solo_active());

    node.set_mining(true, 1, Some([7u8; 32])).unwrap();
    assert!(node.solo_active());
    node.set_mining(false, 0, None).unwrap();
    assert!(!node.solo_active());

    let pk = vec![2u8; goose_rules::crypto::PK_BYTES];
    let addr = goose_rules::hash::address_of(&pk);
    let signin = Signin {
        addr,
        pk,
        expiry: now + 7200,
        sig: vec![3u8; goose_rules::crypto::SIG_BYTES],
    };
    node.set_pool(Some("http://127.0.0.1:18080".into()), Some(signin)).unwrap();
    node.set_mining(true, 1, None).unwrap();
    assert!(!node.solo_active());

    node.close_mining();
    assert!(!node.solo_active());
    let _ = std::fs::remove_dir_all(&d);
}
