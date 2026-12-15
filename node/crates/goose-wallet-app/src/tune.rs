//! The speed test (issue 139): the wallet's own CPU miner tries a few thread counts and pipelined hashing
//! on and off while it mines (shares keep counting), and keeps what made the most hashes on this PC.
//!
//! The person's choices win: the test never saves a thread count to the dial, any change they make (dial,
//! preset, pause, the schedule, Classic mining, a stop) ends it at once, and Classic mining turns both the
//! test and its result off. Huge pages are not tested: they won on every PC measured, and giving 2 GiB of
//! them back can lose them on Windows until a restart. The result line says whether they are on.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};

/// A stored result made with another version of these rules is tested again.
pub const TUNE_REV: u32 = 1;
/// The automatic test runs at most this many times on one PC (a busy PC can spoil a run).
pub const AUTO_TRIES: u32 = 3;
/// Mining must have run this long (the dataset built, the PC settled) before the automatic test.
pub const AUTO_AFTER: Duration = Duration::from_secs(120);

/// Three short windows a step; their median is the step's rate. Wider apart than SPREAD: measured again, up to
/// TRIES times in all, then "busy".
const SUB: f64 = 5.0;
const SUBS: usize = 3;
const SPREAD: f64 = 0.04;
const TRIES: usize = 3;
/// After a thread count changes: the new threads make their VMs and the cores settle.
const SETTLE: f64 = 3.0;
/// A winner over the cache rule is checked again over this long, against the cache rule just after it.
const CONFIRM: f64 = 30.0;
/// More threads must win by this much (more heat for less is no win); pipelining goes off only on this loss.
const MORE_THREADS_WIN: f64 = 0.05;
const PIPE_LOSS: f64 = 0.03;
/// The cache rule measured at the start and at the end may differ this much; more: measured once again, and
/// still more: the PC was busy.
const DRIFT: f64 = 0.05;
/// Other programs' CPU use (the screens, GPU science's feeder, a browser, another miner) is measured with
/// the cache rule's count first. No thread count is tried that would not leave them their cores (with a
/// load more threads take time from it, and seem faster), and a window in which their use moves by more
/// than OTHERS_MOVE cores from that is measured again, then "busy". Over half the PC's threads: "busy".
/// One GPU science task starting or stopping moves about 0.7 cores, so two may swap within it; a program
/// that starts working hard (a game, a build, another miner) moves more.
const OTHERS_MOVE: f64 = 1.5;

/// What the test can see and change in the running miner (the wallet, or a fake one in the tests).
pub trait Rig {
    /// Mine with `n` threads for now (never saved).
    fn set_threads(&self, n: usize);
    fn threads_running(&self) -> usize;
    fn set_pipelining(&self, on: bool);
    /// Mining, in fast mode (a light-mode rate says nothing of this PC's best).
    fn mining_ok(&self) -> bool;
    /// Every hash made so far, and how many datasets were built so far (a window with a build is void).
    fn hashes(&self) -> u64;
    fn builds(&self) -> u64;
    /// CPU seconds used so far by every program (all cores added up) and by this one (hw::cpu_times);
    /// `None` where they cannot be read.
    fn cpu_times(&self) -> Option<(f64, f64)>;
    /// Seconds since some fixed moment, and a wait (the tests run on a clock of their own).
    fn now(&self) -> f64;
    fn sleep(&self, secs: f64);
}

/// The best way to mine on this PC, as the test found it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tuned {
    pub cpu: String, // fingerprint(): another CPU (or rules) tests again
    pub threads: usize,
    pub pipelining: bool,
    pub hs: u64,
    pub pages: Option<String>,
    pub at: u64,
    pub tested_to: usize, // the most threads tried (the automatic test stays at the dial)
}

impl Tuned {
    pub fn to_json(&self) -> Value {
        json!({"cpu": self.cpu, "threads": self.threads, "pipelining": self.pipelining, "hs": self.hs,
               "pages": self.pages, "at": self.at, "tested_to": self.tested_to})
    }

    pub fn from_json(v: &Value) -> Option<Tuned> {
        Some(Tuned {
            cpu: v.get("cpu")?.as_str()?.to_string(),
            threads: (v.get("threads")?.as_u64()? as usize).max(1),
            pipelining: v.get("pipelining")?.as_bool()?,
            hs: v.get("hs")?.as_u64()?,
            pages: v.get("pages").and_then(Value::as_str).map(str::to_string),
            at: v.get("at")?.as_u64()?,
            tested_to: v.get("tested_to").and_then(Value::as_u64).unwrap_or(0) as usize,
        })
    }
}

/// This PC as the test sees it: a result stored for another CPU, or by other rules, is not used.
pub fn fingerprint(brand: Option<&str>, threads: usize, l3: Option<u64>) -> String {
    let brand: String = brand
        .unwrap_or("?")
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    format!("{TUNE_REV}|{brand}|{threads}|{}", l3.map_or(0, |b| b >> 20))
}

/// How a test ended.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    Done(Tuned),
    /// The rates jumped about (other programs used the CPU): nothing is kept.
    Busy,
    /// The person changed something, mining stopped or left fast mode: nothing is kept.
    Stopped,
}

/// What the test is doing, for the screens.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Running { step: usize, of: usize },
    Ended(End),
}

/// What the wallet and the test share: the test reads `epoch` and stops when it moved.
#[derive(Default)]
pub struct Shared {
    /// Moves on every choice of the person's that touches mining (Backend::apply_mining, settings).
    pub epoch: AtomicU64,
    /// The thread count the test mines with now; 0: none (the dial's count).
    pub temp_threads: AtomicUsize,
    /// The dial's thread count, put back when a test ends by itself.
    pub dial: AtomicUsize,
    /// Held by the wallet while it changes mining for the person (Backend::apply_mining), and by the test while
    /// it changes the thread count: the test never lands a change after the person's (a stop stays a stop).
    pub gate: Mutex<()>,
    /// The test running (or last run) is the automatic one.
    pub auto: AtomicBool,
    pub running: AtomicBool,
    /// A test ended and the wallet has not yet kept its result.
    pub fresh: AtomicBool,
    pub status: Mutex<Option<Status>>,
    /// Why the last test ended "busy", in words for the log (the step and the numbers that broke the rule).
    pub why: Mutex<String>,
}

impl Shared {
    pub fn touch(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        self.temp_threads.store(0, Ordering::SeqCst);
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone().unwrap_or(Status::Idle)
    }

    fn set(&self, s: Status) {
        *self.status.lock().unwrap() = Some(s);
    }

    /// Back to idle once the screens have heard how the test ended.
    pub fn clear_ended(&self) {
        let mut g = self.status.lock().unwrap();
        if matches!(*g, Some(Status::Ended(_))) {
            *g = Some(Status::Idle);
        }
    }
}

/// The thread counts to try: the cache rule, halfway to the top, the top (the most the dial allows, or `cap`
/// when that is less).
pub fn candidates(rule: usize, max: usize, cap: usize) -> Vec<usize> {
    let top = max.max(1).min(cap.max(1));
    let rule = rule.clamp(1, max.max(1)).min(top);
    let mut c = vec![rule, (rule + top).div_ceil(2), top];
    c.dedup();
    c
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

struct Run<'a, R: Rig> {
    rig: &'a R,
    sh: &'a Shared,
    epoch: u64,
    /// The cores other programs may use in a window: half the PC's threads until the first step has measured
    /// them, then that and OTHERS_MOVE more.
    others_max: std::cell::Cell<f64>,
}

enum Fail {
    /// Why, in words for the log.
    Busy(String),
    Stopped,
}

impl<R: Rig> Run<'_, R> {
    fn alive(&self) -> Result<(), Fail> {
        if self.sh.epoch.load(Ordering::SeqCst) != self.epoch || !self.rig.mining_ok() {
            return Err(Fail::Stopped);
        }
        Ok(())
    }

    /// Wait `secs`, a second at a time, stopping as soon as the person changes something.
    fn wait(&self, secs: f64) -> Result<(), Fail> {
        let end = self.rig.now() + secs;
        loop {
            self.alive()?;
            let left = end - self.rig.now();
            if left <= 0.0 {
                return Ok(());
            }
            self.rig.sleep(left.min(1.0));
        }
    }

    /// Hashes a second over `secs`, and the cores other programs used; `None` when a dataset was built meanwhile.
    fn window(&self, secs: f64) -> Result<Option<(f64, f64)>, Fail> {
        let (h0, b0, t0, c0) = (self.rig.hashes(), self.rig.builds(), self.rig.now(), self.rig.cpu_times());
        self.wait(secs)?;
        let (h1, b1, t1, c1) = (self.rig.hashes(), self.rig.builds(), self.rig.now(), self.rig.cpu_times());
        let dt = t1 - t0;
        let others = match (c0, c1) {
            (Some((a0, o0)), Some((a1, o1))) if dt > 0.0 => ((a1 - a0) - (o1 - o0)) / dt,
            _ => 0.0,
        };
        Ok((b1 == b0 && dt > 0.0).then(|| (h1.saturating_sub(h0) as f64 / dt, others.max(0.0))))
    }

    /// Mine with `n` threads and `pipe`, and measure: SUBS windows of SUB seconds, or of `long` / SUBS. The
    /// median rate, and the most cores other programs used in a window.
    fn measure(&self, n: usize, pipe: bool, long: Option<f64>) -> Result<(f64, f64), Fail> {
        {
            // under the gate, and only while nothing changed: never after the person's stop or dial
            let _g = self.sh.gate.lock().unwrap_or_else(|e| e.into_inner());
            self.alive()?;
            self.sh.temp_threads.store(n, Ordering::SeqCst);
            self.rig.set_threads(n);
        }
        self.rig.set_pipelining(pipe);
        // a light-mode wallet takes a new thread count with its next piece of work
        let until = self.rig.now() + 20.0;
        while self.rig.threads_running() != n {
            if self.rig.now() > until {
                return Err(Fail::Busy(format!("{n} threads did not start within 20 s")));
            }
            self.wait(0.5)?;
        }
        self.wait(SETTLE)?;
        let mut why = String::new();
        for _ in 0..TRIES {
            let (mut rates, mut others) = (Vec::new(), Vec::new());
            for _ in 0..SUBS {
                match self.window(long.map_or(SUB, |l| l / SUBS as f64))? {
                    Some((r, o)) if o <= self.others_max.get() => {
                        rates.push(r);
                        others.push(o);
                    }
                    Some((_, o)) => {
                        why = format!("other programs used {o:.1} cores, over {:.1}", self.others_max.get());
                        break;
                    }
                    None => {
                        why = "a dataset was built".into();
                        break;
                    }
                }
            }
            if rates.len() < SUBS {
                continue; // a dataset was built, or other programs took more: measure again
            }
            let mid = median(rates.clone());
            let lo = rates.iter().copied().fold(f64::MAX, f64::min);
            let hi = rates.iter().copied().fold(0.0, f64::max);
            let (olo, ohi) = others.iter().fold((f64::MAX, 0.0f64), |(l, h), &o| (l.min(o), h.max(o)));
            if mid > 0.0 && (hi - lo) / mid <= SPREAD && ohi - olo <= OTHERS_MOVE {
                return Ok((mid, ohi));
            }
            why = format!(
                "rates {lo:.0} to {hi:.0} H/s, other programs {olo:.1} to {ohi:.1} cores",
            );
        }
        Err(Fail::Busy(format!("{n} threads: {why}")))
    }
}

/// The test: `rule` is the cache rule's thread count, `max` the most the dial allows, `cap` the most this
/// run may use (the dial for the automatic test). `pipe_was` is put back when nothing is kept. Mining goes
/// on at the end with the dial's own count.
pub fn run<R: Rig>(rig: &R, sh: &Shared, rule: usize, max: usize, cap: usize, pipe_was: bool) -> End {
    let logical = max + 1; // the dial leaves one thread free
    let r = Run {
        rig,
        sh,
        epoch: sh.epoch.load(Ordering::SeqCst),
        others_max: std::cell::Cell::new(logical as f64 / 2.0),
    };
    let mut cands = candidates(rule, max, cap);
    let base_n = cands[0];
    let mut of = cands.len() + 2; // pipelining off, and the check at the end
    let step = |i: usize, of: usize| sh.set(Status::Running { step: i, of });
    let out = (|| -> Result<Tuned, Fail> {
        step(1, of);
        let (mut base, others) = r.measure(base_n, true, None)?;
        r.others_max.set(others + OTHERS_MOVE);
        // leave other programs their cores: never more threads than the rest
        let room = logical.saturating_sub((others + 0.49).ceil() as usize); // half a core to spare
        if room < base_n {
            return Err(Fail::Busy(format!("other programs used {others:.1} cores, leaving room for {room} threads")));
        }
        cands = candidates(rule, max, cap.min(room));
        of = cands.len() + 2;
        step(2, of);
        let off = r.measure(base_n, false, None)?.0;
        let pipe = off <= base * (1.0 + PIPE_LOSS);
        if !pipe {
            base = off;
        }
        let (mut best_n, mut best) = (base_n, base);
        for (i, &n) in cands.iter().enumerate().skip(1) {
            step(2 + i, of);
            let rate = r.measure(n, pipe, None)?.0;
            if rate > best {
                (best_n, best) = (n, rate);
            }
        }
        step(of, of);
        let (pick, mut hs, closing) = if best_n != base_n && best >= base * (1.0 + MORE_THREADS_WIN) {
            let won = r.measure(best_n, pipe, Some(CONFIRM))?.0;
            let again = r.measure(base_n, pipe, Some(CONFIRM))?.0;
            if won >= again * (1.0 + MORE_THREADS_WIN) {
                (best_n, won, again)
            } else {
                (base_n, again, again)
            }
        } else {
            let again = r.measure(base_n, pipe, None)?.0;
            (base_n, again, again)
        };
        let drift = |c: f64| (c - base).abs() > base * DRIFT;
        if drift(closing) {
            // once more: one science task starting or stopping can move a single step
            let last = r.measure(base_n, pipe, None)?.0;
            if drift(last) {
                return Err(Fail::Busy(format!(
                    "{base_n} threads: {base:.0} H/s at the start, {closing:.0} and {last:.0} H/s at the end"
                )));
            }
            if pick == base_n {
                hs = last; // the speed shown is the steady one, not the dip's
            }
        }
        r.alive()?;
        Ok(Tuned {
            cpu: String::new(),
            threads: pick,
            pipelining: pipe,
            hs: hs.round() as u64,
            pages: None,
            at: 0,
            tested_to: *cands.last().unwrap(),
        })
    })();
    // the dial's own count back, unless the person changed something (then theirs already stands and nothing
    // of the test is kept)
    let out = {
        let _g = sh.gate.lock().unwrap_or_else(|e| e.into_inner());
        let changed = sh.epoch.load(Ordering::SeqCst) != r.epoch;
        if !changed && sh.temp_threads.swap(0, Ordering::SeqCst) != 0 {
            rig.set_threads(sh.dial.load(Ordering::SeqCst));
        }
        if changed {
            Err(Fail::Stopped)
        } else {
            out
        }
    };
    let end = match out {
        Ok(t) => {
            rig.set_pipelining(t.pipelining);
            End::Done(t)
        }
        Err(f) => {
            rig.set_pipelining(pipe_was);
            match f {
                Fail::Busy(why) => {
                    *sh.why.lock().unwrap_or_else(|e| e.into_inner()) = why;
                    End::Busy
                }
                Fail::Stopped => End::Stopped,
            }
        }
    };
    sh.set(Status::Ended(end.clone()));
    end
}
