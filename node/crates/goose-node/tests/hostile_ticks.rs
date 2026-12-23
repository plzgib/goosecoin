//! The core thread and the pool member under hostile conditions: a hook that panics ends in
//! `on_fault` (the node stops cleanly), a member does not mine for ever on a parent that its
//! node has not learned, and many reads at once leave turns for all other jobs.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::mine::member::{Action, Reply, Signin, WorkReply, AHEAD_SECONDS};
use goose_node::mine::{Miner, PoolMember};
use goose_node::net::jobs::{Class, CoreHooks, Jobs};
use goose_node::net::limits::NetLimits;
use goose_node::testnet::test_values;
use goose_node::Fault;
use goose_rules::bigint::U512;
use goose_rules::params::Params;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;

fn params() -> Arc<Params> {
    let tp = vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("goose-hostile-ticks-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Hooks {
    panic_in: &'static str,
    faults: Mutex<Vec<String>>,
    after_jobs: AtomicUsize,
}

impl CoreHooks for Hooks {
    fn on_tick(&self, _core: &mut Core) -> Result<(), Fault> {
        Ok(())
    }
    fn on_refresh(&self, _core: &mut Core) {
        if self.panic_in == "refresh" {
            panic!("refresh hook");
        }
    }
    fn after_job(&self, _core: &mut Core) {
        self.after_jobs.fetch_add(1, Ordering::SeqCst);
        if self.panic_in == "after_job" {
            panic!("after_job hook");
        }
    }
    fn on_fault(&self, f: &Fault) {
        self.faults.lock().unwrap().push(f.0.clone());
    }
}

/// Runs a core thread whose hook `panic_in` panics: the panic is reported through `on_fault` and
/// the thread goes on serving jobs.
fn hook_panic(panic_in: &'static str) {
    let d = dir(panic_in);
    let core = Core::open(params(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let jobs = Arc::new(Jobs::new(NetLimits::default()));
    let hooks = Arc::new(Hooks {
        panic_in,
        faults: Mutex::new(vec![]),
        after_jobs: AtomicUsize::new(0),
    });
    let (j, h) = (jobs.clone(), hooks.clone());
    let t = std::thread::spawn(move || j.run(core, h));
    // the first tick runs the hooks at once
    let end = Instant::now() + Duration::from_secs(20);
    while hooks.faults.lock().unwrap().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        hooks.faults.lock().unwrap().iter().any(|f| f.contains("hook")),
        "{:?}",
        hooks.faults.lock().unwrap()
    );
    // the core thread is still there and answers a job
    let tip = jobs.call(Class::Reads, 10.0, |c| Ok(c.tip.height)).unwrap();
    assert_eq!(tip, 0);
    jobs.stop();
    t.join().expect("the core thread did not end in a panic");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_panic_in_the_after_job_hook_is_a_fault_and_the_core_thread_lives() {
    hook_panic("after_job");
}

#[test]
fn a_panic_in_the_refresh_hook_is_a_fault_and_the_core_thread_lives() {
    hook_panic("refresh");
}

#[test]
fn blocks_payments_and_control_jobs_are_served_while_more_reads_wait_than_it_can_answer() {
    let d = dir("reads");
    let core = Core::open(params(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let jobs = Arc::new(Jobs::new(NetLimits { starve_seconds: 0.05, ..NetLimits::default() }));
    let hooks = Arc::new(Hooks {
        panic_in: "",
        faults: Mutex::new(vec![]),
        after_jobs: AtomicUsize::new(0),
    });
    let (j, h) = (jobs.clone(), hooks.clone());
    let t = std::thread::spawn(move || j.run(core, h));
    let done = Arc::new(AtomicBool::new(false));
    // `cls` is asked for again and again, `n` callers at once
    let flood = |cls: Class, n: usize| {
        let served = Arc::new(AtomicUsize::new(0));
        let callers: Vec<_> = (0..n)
            .map(|_| {
                let (jobs, done, served) = (jobs.clone(), done.clone(), served.clone());
                std::thread::spawn(move || {
                    while !done.load(Ordering::SeqCst) {
                        let _ = jobs.call(cls, 30.0, |_| {
                            std::thread::sleep(Duration::from_millis(5));
                            Ok(())
                        });
                        served.fetch_add(1, Ordering::SeqCst);
                    }
                })
            })
            .collect();
        (served, callers)
    };
    // 40 callers of 5 ms reads
    let (reads, mut callers) = flood(Class::Reads, 40);
    std::thread::sleep(Duration::from_millis(600));
    let mut waits = vec![];
    for cls in [Class::Control, Class::Blocks, Class::Entries] {
        let t0 = Instant::now();
        let r = jobs.call(cls, 5.0, |_| Ok(()));
        waits.push((format!("{cls:?}"), r.is_ok(), t0.elapsed()));
    }
    // one caller of blocks, one after the other, on top, as while the node follows the chain: each
    // payment has its turn after a few jobs
    let (blocks, more) = flood(Class::Blocks, 1);
    callers.extend(more);
    std::thread::sleep(Duration::from_millis(300));
    let before = (reads.load(Ordering::SeqCst), blocks.load(Ordering::SeqCst));
    let mut jobs_before = vec![];
    for _ in 0..5 {
        let (h, t0) = (hooks.clone(), Instant::now());
        let n = hooks.after_jobs.load(Ordering::SeqCst);
        let r = jobs.call(Class::Entries, 30.0, move |_| Ok(h.after_jobs.load(Ordering::SeqCst) - n));
        waits.push(("Entries behind blocks and reads".into(), r.is_ok(), t0.elapsed()));
        jobs_before.extend(r);
    }
    std::thread::sleep(Duration::from_millis(500));
    let after = (reads.load(Ordering::SeqCst), blocks.load(Ordering::SeqCst));
    done.store(true, Ordering::SeqCst);
    for c in callers {
        c.join().unwrap();
    }
    jobs.stop();
    t.join().unwrap();
    let _ = std::fs::remove_dir_all(&d);
    println!("{waits:?}, jobs before a payment {jobs_before:?}, reads and blocks served {before:?} then {after:?}");
    assert!(waits.iter().all(|w| w.1), "{waits:?}");
    // up to 10 in the 50 ms until its turn comes, the running one and seven more
    assert!(jobs_before.iter().all(|&n| n <= 30), "{jobs_before:?}");
    assert!(after.0 > before.0 && after.1 > before.1, "both go on: {before:?} then {after:?}");
}

fn signed_in(m: &mut PoolMember, core: &Core, now: u64) {
    let signin = Signin {
        addr: [1; 32],
        pk: vec![2; 32],
        expiry: now + 7200,
        sig: vec![3; 64],
    };
    m.set_signin(signin.clone());
    let reply = Reply::Hello {
        session: "s".into(),
        until: now + 36000,
    };
    m.answer(core, &Action::Hello(signin), Some(reply), now).unwrap();
}

/// Work one block above the tip on a parent the node has no header of.
fn unknown_work(core: &Core, parent: u8, job: &str) -> WorkReply {
    // the parent is unknown, so only the form of the target is checked
    let target = params().pow_limit;
    let mut h = vec![0u8; 194];
    h[0] = 1;
    h[2..10].copy_from_slice(&(core.tip.height + 1).to_le_bytes());
    h[10..42].copy_from_slice(&[parent; 32]);
    h[50..82].copy_from_slice(&target);
    WorkReply {
        job: Some(job.into()),
        header: Some(h),
        target: Some(target),
        share_target: Some(target),
        height: Some(core.tip.height + 1),
    }
}

#[test]
fn a_member_stops_mining_a_parent_its_node_never_learns_until_the_work_changes() {
    let d = dir("ahead");
    let p = params();
    let core = Core::open(p.clone(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut m = PoolMember::new(p.clone(), Arc::new(Miner::new(p)), false);
    let now = GENESIS + 30;
    signed_in(&mut m, &core, now);
    let work = |m: &mut PoolMember, parent: u8, job: &str, t: u64| {
        let w = Action::Work("s".into());
        m.answer(&core, &w, Some(Reply::Work(unknown_work(&core, parent, job))), t)
            .unwrap();
    };

    work(&mut m, 9, "a", now);
    assert!(m.status(now).working, "work on an unknown parent is mined for a while");
    m.actions(&core, now + AHEAD_SECONDS - 1, true).unwrap();
    assert!(m.status(now).working);
    m.actions(&core, now + AHEAD_SECONDS, true).unwrap();
    assert!(!m.status(now).working);
    assert!(m.status(now).alarms.contains(&"pool_ahead"));

    // the pool sends the same parent again, with a new job: it is not mined
    let t = now + AHEAD_SECONDS + 5;
    work(&mut m, 9, "b", t);
    assert!(!m.status(t).working, "the same parent gets no fresh timer");
    work(&mut m, 9, "c", t + AHEAD_SECONDS * 3);
    assert!(!m.status(t).working);

    // other work is looked at again, and the member goes on by itself
    work(&mut m, 8, "d", t + AHEAD_SECONDS * 3 + 1);
    assert!(m.status(t).working, "work on another parent is mined again");
    let _ = std::fs::remove_dir_all(&d);
}
