//! The speed test (issue 139) on a fake miner with a clock of its own: what it picks, when it keeps
//! nothing, and that a change of the person's ends it at once.

use std::cell::Cell;
use std::sync::atomic::Ordering;

use goose_wallet_app::tune::{self, candidates, fingerprint, End, Rig, Shared, Status, Tuned};

/// A miner whose rate is `rate(threads, pipelining)` hashes a second, times `drift(now)`.
struct Fake<'a> {
    rate: &'a dyn Fn(usize, bool) -> f64,
    drift: &'a dyn Fn(f64) -> f64,
    threads: Cell<usize>,
    pipe: Cell<bool>,
    t: Cell<f64>,
    h: Cell<f64>,
    max_seen: Cell<usize>,
    /// Cores other programs use at a time; `None`: CPU times cannot be read (macOS).
    others: Option<&'a dyn Fn(f64) -> f64>,
    cpu: Cell<(f64, f64)>,
    /// The person changes something at this time (the shared epoch moves).
    touch_at: Option<(f64, &'a Shared)>,
}

impl<'a> Fake<'a> {
    fn new(rate: &'a dyn Fn(usize, bool) -> f64) -> Fake<'a> {
        Fake {
            rate,
            drift: &|_| 1.0,
            threads: Cell::new(1),
            pipe: Cell::new(true),
            t: Cell::new(0.0),
            h: Cell::new(0.0),
            max_seen: Cell::new(0),
            others: Some(&|_| 0.2),
            cpu: Cell::new((0.0, 0.0)),
            touch_at: None,
        }
    }
}

impl Rig for Fake<'_> {
    fn set_threads(&self, n: usize) {
        self.threads.set(n);
        self.max_seen.set(self.max_seen.get().max(n));
    }
    fn threads_running(&self) -> usize {
        self.threads.get()
    }
    fn set_pipelining(&self, on: bool) {
        self.pipe.set(on);
    }
    fn mining_ok(&self) -> bool {
        true
    }
    fn hashes(&self) -> u64 {
        self.h.get() as u64
    }
    fn builds(&self) -> u64 {
        0
    }
    fn cpu_times(&self) -> Option<(f64, f64)> {
        self.others.map(|_| self.cpu.get())
    }
    fn now(&self) -> f64 {
        self.t.get()
    }
    fn sleep(&self, secs: f64) {
        let steps = (secs * 10.0).ceil().max(1.0) as usize;
        for _ in 0..steps {
            let dt = secs / steps as f64;
            let r = (self.rate)(self.threads.get(), self.pipe.get()) * (self.drift)(self.t.get());
            self.h.set(self.h.get() + r * dt);
            let (all, own) = self.cpu.get();
            let mine = self.threads.get() as f64;
            let theirs = self.others.map_or(0.0, |f| f(self.t.get()));
            self.cpu.set((all + (mine + theirs) * dt, own + mine * dt));
            self.t.set(self.t.get() + dt);
            if let Some((at, sh)) = self.touch_at {
                if self.t.get() >= at && self.t.get() - dt < at {
                    sh.touch();
                }
            }
        }
    }
}

fn done(e: End) -> Tuned {
    match e {
        End::Done(t) => t,
        other => panic!("expected a result, got {other:?}"),
    }
}

/// The 13700K shape: 15 threads (the cache rule) and 23 about the same, pipelining a little faster.
fn flat(n: usize, pipe: bool) -> f64 {
    (500.0 * n.min(15) as f64 + 10.0 * n.saturating_sub(15) as f64) * if pipe { 1.02 } else { 1.0 }
}

#[test]
fn a_tie_keeps_the_cache_rule_and_pipelining() {
    let sh = Shared::default();
    let f = Fake::new(&flat);
    let t = done(tune::run(&f, &sh, 15, 23, 23, true));
    assert_eq!((t.threads, t.pipelining, t.tested_to), (15, true, 23));
    assert!((t.hs as f64 - 7650.0).abs() < 80.0, "{}", t.hs);
    assert_eq!(f.max_seen.get(), 23);
    assert!(f.pipe.get());
    assert!(f.t.get() < 240.0, "took {} s", f.t.get());
    assert_eq!(sh.status(), Status::Ended(End::Done(t)));
}

#[test]
fn more_threads_win_only_by_five_percent() {
    let sh = Shared::default();
    // a big-cache CPU where the rule undercounts: 23 threads mine 20% more
    let more = |n: usize, _p: bool| 400.0 * n.min(23) as f64 * if n >= 19 { 1.0 } else { 0.83 * 23.0 / 19.0 };
    let t = done(tune::run(&Fake::new(&more), &sh, 15, 23, 23, true));
    assert_eq!(t.threads, 23);
    // 3% more is not worth the heat
    let little = |n: usize, _p: bool| if n > 15 { 7725.0 } else { 7500.0 };
    let t = done(tune::run(&Fake::new(&little), &sh, 15, 23, 23, true));
    assert_eq!(t.threads, 15);
}

#[test]
fn pipelining_goes_off_only_on_a_clear_loss() {
    let sh = Shared::default();
    let slow_pipe = |n: usize, p: bool| 500.0 * n as f64 * if p { 0.90 } else { 1.0 };
    let f = Fake::new(&slow_pipe);
    let t = done(tune::run(&f, &sh, 8, 8, 8, true));
    assert!(!t.pipelining);
    assert!(!f.pipe.get(), "the miner was left on the result");
    let near = |n: usize, p: bool| 500.0 * n as f64 * if p { 0.99 } else { 1.0 };
    assert!(done(tune::run(&Fake::new(&near), &sh, 8, 8, 8, true)).pipelining);
}

#[test]
fn a_busy_pc_keeps_nothing() {
    let sh = Shared::default();
    // a game starts a minute in: everything is 20% slower from then on
    let mut f = Fake::new(&flat);
    f.drift = &|t| if t > 60.0 { 0.8 } else { 1.0 };
    assert_eq!(tune::run(&f, &sh, 15, 23, 23, false), End::Busy);
    assert!(!f.pipe.get(), "pipelining is put back as it was");
    // rates that jump about in every window
    let mut f = Fake::new(&flat);
    f.drift = &|t| if (t as u64 / 2).is_multiple_of(2) { 1.0 } else { 0.7 };
    assert_eq!(tune::run(&f, &sh, 15, 23, 23, true), End::Busy);
}

#[test]
fn a_change_of_the_persons_ends_it_at_once() {
    let sh = Shared::default();
    let mut f = Fake::new(&flat);
    f.touch_at = Some((30.0, &sh));
    assert_eq!(tune::run(&f, &sh, 15, 23, 23, true), End::Stopped);
    assert!(f.t.get() < 32.0, "ran on to {} s", f.t.get());
    assert_eq!(
        sh.temp_threads.load(Ordering::SeqCst),
        0,
        "the dial's count is the one that stands"
    );
    assert!(f.pipe.get());
}

#[test]
fn the_automatic_test_never_goes_above_the_dial() {
    let sh = Shared::default();
    let f = Fake::new(&flat);
    let t = done(tune::run(&f, &sh, 15, 23, 15, true));
    assert_eq!(f.max_seen.get(), 15);
    assert_eq!((t.threads, t.tested_to), (15, 15));
    assert_eq!(candidates(15, 23, 15), vec![15]);
    assert_eq!(candidates(15, 23, 23), vec![15, 19, 23]);
    assert_eq!(candidates(8, 8, 8), vec![8]);
    assert_eq!(candidates(4, 7, 5), vec![4, 5]);
    assert_eq!(candidates(15, 23, 20), vec![15, 18, 20]);
    assert_eq!(candidates(1, 1, 1), vec![1]);
}

#[test]
fn a_result_is_kept_for_its_own_cpu_only() {
    let a = fingerprint(Some("13th Gen Intel(R) Core(TM) i7-13700K"), 24, Some(30 << 20));
    assert_ne!(a, fingerprint(Some("AMD Ryzen 7 5825U"), 16, Some(16 << 20)));
    assert_ne!(
        a,
        fingerprint(Some("13th Gen Intel(R) Core(TM) i7-13700K"), 16, Some(30 << 20))
    );
    assert!(a.starts_with(&format!("{}|", tune::TUNE_REV)));
    let t = Tuned {
        cpu: a,
        threads: 15,
        pipelining: true,
        hs: 7795,
        pages: Some("huge pages".into()),
        at: 1,
        tested_to: 23,
    };
    assert_eq!(Tuned::from_json(&t.to_json()), Some(t));
    assert_eq!(Tuned::from_json(&serde_json::json!({"threads": 3})), None);
}

#[test]
fn other_programs_keep_their_cores() {
    let sh = Shared::default();
    // another miner on 4 cores all along (spaceship's case): where more threads would take time from it, it
    // would seem faster; no count above 24 - 5 = 19 threads is tried, and 15 to 19 are about equal there
    let mut f = Fake::new(&flat);
    f.others = Some(&|_| 4.0);
    let t = done(tune::run(&f, &sh, 15, 23, 23, true));
    assert_eq!((t.threads, t.tested_to), (15, 19));
    assert_eq!(f.max_seen.get(), 19);
    // GPU science's feeder and the screens, about 1.5 cores: up to 22 threads
    let mut f = Fake::new(&flat);
    f.others = Some(&|_| 1.5);
    assert_eq!(done(tune::run(&f, &sh, 15, 23, 23, true)).tested_to, 22);
    // a load that comes in the middle (a game starts): measured again, then busy; never a pick
    let mut f = Fake::new(&flat);
    f.others = Some(&|t| if t > 40.0 { 4.0 } else { 0.3 });
    assert_eq!(tune::run(&f, &sh, 15, 23, 23, true), End::Busy);
    // most of the PC busy already: busy at once
    let mut f = Fake::new(&flat);
    f.others = Some(&|_| 14.0);
    assert_eq!(tune::run(&f, &sh, 15, 23, 23, true), End::Busy);
    // where CPU times cannot be read, the steady rates alone decide
    let mut f = Fake::new(&flat);
    f.others = None;
    assert_eq!(done(tune::run(&f, &sh, 15, 23, 23, true)).threads, 15);
}

#[test]
fn science_tasks_coming_and_going_do_not_make_it_busy() {
    let sh = Shared::default();
    // spaceship with GPU science: other programs at 7 to 8.2 cores as tasks start and stop every 20 s
    let mut f = Fake::new(&flat);
    f.others = Some(&|t| if ((t / 20.0) as u64).is_multiple_of(2) { 7.0 } else { 8.2 });
    let t = done(tune::run(&f, &sh, 15, 23, 23, true));
    assert_eq!(t.threads, 15);
    assert!((15..=16).contains(&t.tested_to), "{}", t.tested_to);
}

#[test]
fn the_closing_check_gets_a_second_try_and_says_why_it_was_busy() {
    let sh = Shared::default();
    let f = Fake::new(&flat);
    done(tune::run(&f, &sh, 15, 23, 23, true));
    let end = f.t.get(); // the closing step is the last 3 + 15 s
    // a dip of 7% during the closing step only: measured once more, and kept
    let mut f = Fake::new(&flat);
    let dip = move |t: f64| if t > end - 17.0 && t < end - 1.0 { 0.93 } else { 1.0 };
    f.drift = &dip;
    let t = done(tune::run(&f, &sh, 15, 23, 23, true));
    assert_eq!(t.threads, 15);
    assert!((t.hs as f64 - 7650.0).abs() < 80.0, "the dip's speed was kept: {}", t.hs);
    // a lasting drop: busy, and the log says why
    let mut f = Fake::new(&flat);
    let drop = move |t: f64| if t > end - 17.0 { 0.93 } else { 1.0 };
    f.drift = &drop;
    assert_eq!(tune::run(&f, &sh, 15, 23, 23, true), End::Busy);
    let why = sh.why.lock().unwrap().clone();
    assert!(why.contains("at the start"), "{why}");
    // a load that comes in the middle: the log names the cores
    let mut f = Fake::new(&flat);
    f.others = Some(&|t| if t > 40.0 { 4.0 } else { 0.3 });
    assert_eq!(tune::run(&f, &sh, 15, 23, 23, true), End::Busy);
    let why = sh.why.lock().unwrap().clone();
    assert!(why.contains("other programs used"), "{why}");
}
