//! The one thread that owns the Core, and its queues (net/jobs.py).
//!
//! Every call that changes the Core or reads its store is a job of one of four classes, each with
//! its own bounded queue; a full queue refuses at once (`Busy`, answered 503 `busy`). The thread
//! takes the first job of the first class in the order CONTROL, BLOCKS, ENTRIES, READS, except that
//! a lower class whose first job has waited STARVE_SECONDS gets the next turn. It also ticks the
//! core once a second and refreshes what the answers that never wait for it read.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::core::Core;
use crate::Fault;

use super::limits::NetLimits;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Control = 0,
    Blocks = 1,
    Entries = 2,
    Reads = 3,
}

#[derive(Debug)]
pub enum JobErr {
    Busy,
    Timeout,
    Fault(Fault),
}

type JobFn = Box<dyn FnOnce(&mut Core) + Send>;

struct Job {
    f: JobFn,
    cls: Class,
    t0: Instant,
    cancelled: Arc<AtomicBool>,
}

struct Queues {
    q: [VecDeque<Job>; 4],
    stop: bool,
    wake: bool,
}

pub struct Jobs {
    lim: NetLimits,
    inner: Mutex<Queues>,
    cv: Condvar,
}

/// What the core thread does besides the jobs.
pub trait CoreHooks: Send + Sync {
    /// Once a second.
    fn on_tick(&self, core: &mut Core) -> Result<(), Fault>;
    /// After jobs that may have changed what the tip-only answers read (and after each tick).
    fn on_refresh(&self, core: &mut Core);
    /// After every job (cheap: publishes the tip).
    fn after_job(&self, core: &mut Core);
    /// A fault of the core: the node stops.
    fn on_fault(&self, f: &Fault);
    /// Fast path for latency-sensitive work (the wallet's own-node miner when mining alone):
    /// called on `Jobs::wake()` and every ~50 ms while `want_fast()` is true. Default: no-op.
    fn on_fast(&self, _core: &mut Core) -> Result<(), Fault> {
        Ok(())
    }
    /// Whether the core thread should wake every ~50 ms to call `on_fast`. Default: false.
    fn want_fast(&self) -> bool {
        false
    }
}

/// A hook of the core thread runs under the same guard as a tick: a panic in it stops the node
/// cleanly through `on_fault`, and never ends the core thread unseen.
fn guarded(hooks: &dyn CoreHooks, core: &mut Core, f: impl FnOnce(&dyn CoreHooks, &mut Core)) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(hooks, core))).is_err() {
        hooks.on_fault(&Fault("a hook of the core thread panicked".into()));
    }
}

impl Jobs {
    pub fn new(lim: NetLimits) -> Jobs {
        Jobs {
            lim,
            inner: Mutex::new(Queues { q: Default::default(), stop: false, wake: false }),
            cv: Condvar::new(),
        }
    }

    fn cap(&self, c: Class) -> usize {
        match c {
            Class::Control => self.lim.queue_control,
            Class::Blocks => self.lim.queue_blocks,
            Class::Entries => self.lim.queue_entries,
            Class::Reads => self.lim.queue_reads,
        }
    }

    /// Runs `f(core)` on the core thread and waits for its value.
    pub fn call<T: Send + 'static>(
        &self,
        cls: Class,
        timeout: f64,
        f: impl FnOnce(&mut Core) -> Result<T, Fault> + Send + 'static,
    ) -> Result<T, JobErr> {
        let (tx, rx) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut g = self.inner.lock().unwrap();
            if g.stop || g.q[cls as usize].len() >= self.cap(cls) {
                return Err(JobErr::Busy);
            }
            g.q[cls as usize].push_back(Job {
                f: Box::new(move |c: &mut Core| {
                    let _ = tx.send(f(c));
                }),
                cls,
                t0: Instant::now(),
                cancelled: cancelled.clone(),
            });
            self.cv.notify_one();
        }
        match rx.recv_timeout(Duration::from_secs_f64(timeout)) {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(f)) => Err(JobErr::Fault(f)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                cancelled.store(true, Ordering::SeqCst);
                Err(JobErr::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(JobErr::Busy),
        }
    }

    pub fn stop(&self) {
        let mut g = self.inner.lock().unwrap();
        g.stop = true;
        self.cv.notify_all();
    }

    /// Wakes the core thread to run `on_fast` at once without queuing a job.
    pub fn wake(&self) {
        let mut g = self.inner.lock().unwrap();
        if !g.wake {
            g.wake = true;
            self.cv.notify_one();
        }
    }

    fn pick(&self, g: &mut Queues) -> Option<Job> {
        let first = (0..4).find(|&c| !g.q[c].is_empty())?;
        for c in (first + 1..4).rev() {
            while g.q[c].front().is_some_and(|j| j.cancelled.load(Ordering::SeqCst)) {
                g.q[c].pop_front();
            }
            if g.q[c].front().is_some_and(|j| j.t0.elapsed().as_secs_f64() >= self.lim.starve_seconds) {
                return g.q[c].pop_front();
            }
        }
        g.q[first].pop_front()
    }

    /// The core thread: runs until `stop`.
    pub fn run(&self, mut core: Core, hooks: Arc<dyn CoreHooks>) {
        let tick_every = Duration::from_secs(1);
        let fast_every = Duration::from_millis(50);
        let mut last_tick = Instant::now() - tick_every;
        let mut last_fast = Instant::now();
        let mut dirty = false;
        let mut last_refresh = Instant::now();
        loop {
            let fast = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hooks.want_fast())) {
                Ok(v) => v,
                Err(_) => {
                    hooks.on_fault(&Fault("a hook of the core thread panicked".into()));
                    false
                }
            };
            let (job, woken) = {
                let mut g = self.inner.lock().unwrap();
                loop {
                    if g.stop {
                        for q in g.q.iter_mut() {
                            q.clear(); // dropping a job drops its sender: the caller gets Busy
                        }
                        return;
                    }
                    let j = self.pick(&mut g);
                    let w = std::mem::take(&mut g.wake);
                    let tick_due = last_tick.elapsed() >= tick_every;
                    let fast_due = fast && last_fast.elapsed() >= fast_every;
                    if j.is_some() || w || tick_due || fast_due {
                        break (j, w);
                    }
                    let mut wait = tick_every.saturating_sub(last_tick.elapsed());
                    if fast {
                        wait = wait.min(fast_every.saturating_sub(last_fast.elapsed()));
                    }
                    wait = wait.max(Duration::from_millis(if fast { 1 } else { 10 }));
                    g = self.cv.wait_timeout(g, wait).unwrap().0;
                }
            };
            if let Some(j) = job {
                if !j.cancelled.load(Ordering::SeqCst) {
                    // a job that panics loses its answer (the caller sees busy), never the core thread,
                    // as the Python's loop catches every exception of a job
                    let f = j.f;
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut core))).is_err() {
                        super::guard::log::error("a job of the core thread failed; the node goes on");
                    }
                    guarded(&*hooks, &mut core, |h, c| h.after_job(c));
                    if j.cls != Class::Reads {
                        dirty = true;
                    }
                }
            }
            let mut ran_tick = false;
            if last_tick.elapsed() >= tick_every {
                last_tick = Instant::now();
                last_fast = last_tick;
                ran_tick = true;
                // a tick runs under the same guard as a job
                let ticked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hooks.on_tick(&mut core)));
                match ticked {
                    Ok(Ok(())) => {}
                    Ok(Err(f)) => hooks.on_fault(&f),
                    // a panic in a tick stops the node cleanly, so that it can be restarted, rather than
                    // ending the core thread while the process looks alive
                    Err(_) => hooks.on_fault(&Fault("a tick of the core thread panicked".into())),
                }
                guarded(&*hooks, &mut core, |h, c| h.after_job(c));
                guarded(&*hooks, &mut core, |h, c| h.on_refresh(c));
                dirty = false;
                last_refresh = Instant::now();
            }
            if woken || (!ran_tick && fast && last_fast.elapsed() >= fast_every) {
                last_fast = Instant::now();
                let prev_tip = core.tip.clone();
                let ticked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hooks.on_fast(&mut core)));
                match ticked {
                    Ok(Ok(())) => {}
                    Ok(Err(f)) => hooks.on_fault(&f),
                    Err(_) => hooks.on_fault(&Fault("a hook of the core thread panicked".into())),
                }
                if !Arc::ptr_eq(&prev_tip, &core.tip) {
                    guarded(&*hooks, &mut core, |h, c| h.after_job(c));
                    dirty = true;
                }
            }
            if dirty && last_refresh.elapsed() >= Duration::from_millis(250) {
                guarded(&*hooks, &mut core, |h, c| h.on_refresh(c));
                dirty = false;
                last_refresh = Instant::now();
            }
        }
    }
}
