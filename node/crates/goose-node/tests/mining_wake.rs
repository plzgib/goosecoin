//! Mining hears of a block at once: the core thread runs `on_quick` between its one-second ticks while there is
//! work for it (a new tip, or mining alone), so a block found alone is handed in, and new work handed out, within
//! a few tens of milliseconds instead of up to a second later. (Idea from SidGrip, community PR #73.)

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::jobs::{Class, CoreHooks, Jobs};
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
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

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-mining-wake-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn core(d: &std::path::Path) -> Core {
    Core::open(params(), &d.join("node"), None, &[], U512::ZERO, Limits::default()).unwrap()
}

#[derive(Default)]
struct Hooks {
    quick: AtomicBool,
    fail_in_quick: &'static str,
    ticks: AtomicUsize,
    quicks: AtomicUsize,
    faults: Mutex<Vec<String>>,
}

impl CoreHooks for Hooks {
    fn on_tick(&self, _core: &mut Core) -> Result<(), Fault> {
        self.ticks.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn on_refresh(&self, _core: &mut Core) {}
    fn after_job(&self, _core: &mut Core) {}
    fn on_fault(&self, f: &Fault) {
        self.faults.lock().unwrap().push(f.0.clone());
    }
    fn quick(&self) -> bool {
        self.quick.load(Ordering::SeqCst)
    }
    fn on_quick(&self, _core: &mut Core) -> Result<(), Fault> {
        self.quicks.fetch_add(1, Ordering::SeqCst);
        match self.fail_in_quick {
            "panic" => panic!("quick hook"),
            "fault" => Err(Fault("quick hook fault".into())),
            _ => Ok(()),
        }
    }
}

fn run(name: &str, hooks: Hooks) -> (Arc<Jobs>, Arc<Hooks>, std::thread::JoinHandle<()>, PathBuf) {
    let d = dir(name);
    let c = core(&d);
    let jobs = Arc::new(Jobs::new(NetLimits::default()));
    let hooks = Arc::new(hooks);
    let (j, h) = (jobs.clone(), hooks.clone());
    let t = std::thread::spawn(move || j.run(c, h));
    (jobs, hooks, t, d)
}

#[test]
fn work_between_the_ticks_runs_many_times_a_second() {
    let (jobs, hooks, t, d) = run("between", Hooks { quick: AtomicBool::new(true), ..Default::default() });
    std::thread::sleep(Duration::from_millis(700));
    let (ticks, quicks) = (hooks.ticks.load(Ordering::SeqCst), hooks.quicks.load(Ordering::SeqCst));
    // one tick at the start, the next at a second; the quick step every 50 ms in between (a slow machine
    // still manages a few)
    assert!(ticks <= 1, "ticks: {ticks}");
    assert!(quicks >= 4, "only {quicks} quick steps in 700 ms");
    assert!(quicks <= 16, "{quicks} quick steps in 700 ms: faster than every 50 ms");
    jobs.stop();
    t.join().unwrap();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn with_nothing_to_do_between_the_ticks_the_core_thread_waits_for_the_tick() {
    let (jobs, hooks, t, d) = run("idle", Hooks::default());
    std::thread::sleep(Duration::from_millis(1_300));
    assert_eq!(hooks.quicks.load(Ordering::SeqCst), 0);
    assert!(hooks.ticks.load(Ordering::SeqCst) >= 1);
    // and it turns on and off with the hook's answer
    hooks.quick.store(true, Ordering::SeqCst);
    let end = Instant::now() + Duration::from_secs(5);
    while hooks.quicks.load(Ordering::SeqCst) == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(hooks.quicks.load(Ordering::SeqCst) > 0);
    hooks.quick.store(false, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    let n = hooks.quicks.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(hooks.quicks.load(Ordering::SeqCst), n, "the quick step went on after the hook said no");
    jobs.stop();
    t.join().unwrap();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_quick_step_does_not_hold_up_jobs() {
    let (jobs, _hooks, t, d) = run("jobs", Hooks { quick: AtomicBool::new(true), ..Default::default() });
    let t0 = Instant::now();
    for _ in 0..200 {
        assert_eq!(jobs.call(Class::Reads, 10.0, |c| Ok(c.tip.height)).unwrap(), 0);
    }
    assert!(t0.elapsed() < Duration::from_secs(3), "200 reads took {:?}", t0.elapsed());
    jobs.stop();
    t.join().unwrap();
    let _ = std::fs::remove_dir_all(&d);
}

/// A panic or a fault in the quick step reaches `on_fault` (the node stops), and the core thread lives.
fn quick_fails(how: &'static str, word: &str) {
    let (jobs, hooks, t, d) = run(how, Hooks { quick: AtomicBool::new(true), fail_in_quick: how, ..Default::default() });
    let end = Instant::now() + Duration::from_secs(20);
    while hooks.faults.lock().unwrap().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(hooks.faults.lock().unwrap().iter().any(|f| f.contains(word)), "{:?}", hooks.faults.lock().unwrap());
    assert_eq!(jobs.call(Class::Reads, 10.0, |c| Ok(c.tip.height)).unwrap(), 0);
    jobs.stop();
    t.join().expect("the core thread did not end in a panic");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_panic_in_the_quick_step_is_a_fault_and_the_core_thread_lives() {
    quick_fails("panic", "quick step");
}

#[test]
fn a_fault_in_the_quick_step_stops_the_node_as_one_in_a_tick() {
    quick_fails("fault", "quick hook fault");
}

/// A node mining alone (test hash, easy start target: blocks come almost at once).
fn alone(name: &str) -> (Arc<Node>, PathBuf) {
    let d = dir(name);
    let c = core(&d);
    let real = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let o = Options {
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
        clock_offset: (GENESIS + 10) as i64 - real as i64,
    };
    let n = Node::new(c, NetLimits::default(), o, None).unwrap();
    n.start();
    (n, d)
}

/// How long mining alone takes to its first block, from the switch on.
fn first_block(name: &str) -> Duration {
    let (n, d) = alone(name);
    // let the first tick pass, so the wait below is not the start's own tick
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(n.tip().height, 0);
    let t0 = Instant::now();
    n.set_mining(true, 1, Some([7u8; 32])).unwrap();
    let end = t0 + Duration::from_secs(20);
    while n.tip().height == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(2));
    }
    let took = t0.elapsed();
    let mut st = serde_json::Map::new();
    n.mining_status(&mut st);
    // on a busy PC the next block can be in as well by the time this thread looks
    assert!(n.tip().height >= 1, "no block in 20 s: {st:?}");
    n.set_mining(false, 0, None).unwrap();
    n.stop();
    let _ = std::fs::remove_dir_all(&d);
    took
}

#[test]
fn a_block_found_alone_is_handed_in_before_the_next_tick() {
    // before: the work went out at the next tick and the block came in at the tick after, never under a second. A busy PC
    // can take that long as well, so one quick start of five is the proof
    let took: Vec<_> = (0..5).map(|k| first_block(&format!("solo{k}"))).collect();
    assert!(took.iter().any(|t| *t < Duration::from_millis(900)), "the first blocks took {took:?}");
}
