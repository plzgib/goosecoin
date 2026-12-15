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
    /// Work between the ticks is waiting (mining alone: its threads may have found a block, or the tip moved):
    /// `on_quick` runs as soon as no job waits, at most every QUICK. Cheap: read under the queue's lock.
    fn quick(&self) -> bool {
        false
    }
    /// A fault stops the node as one in a tick does.
    fn on_quick(&self, _core: &mut Core) -> Result<(), Fault> {
        Ok(())
    }
}

/// How often `on_quick` may run: a miner hears of a new block, and hands in its own, within this instead of the
/// next tick (a second). (Idea from SidGrip, community PR #73.)
const QUICK: Duration = Duration::from_millis(50);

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
            inner: Mutex::new(Queues { q: Default::default(), stop: false }),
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
        let mut last_tick = Instant::now() - tick_every;
        let mut dirty = false;
        let mut last_refresh = Instant::now();
        let mut last_quick = Instant::now() - QUICK;
        loop {
            let job = {
                let mut g = self.inner.lock().unwrap();
                loop {
                    if g.stop {
                        for q in g.q.iter_mut() {
                            q.clear(); // dropping a job drops its sender: the caller gets Busy
                        }
                        return;
                    }
                    let j = self.pick(&mut g);
                    let quick = hooks.quick();
                    if j.is_some() || last_tick.elapsed() >= tick_every || (quick && last_quick.elapsed() >= QUICK) {
                        break j;
                    }
                    let mut wait = tick_every.saturating_sub(last_tick.elapsed());
                    if quick {
                        wait = wait.min(QUICK.saturating_sub(last_quick.elapsed()));
                    }
                    g = self.cv.wait_timeout(g, wait.max(Duration::from_millis(10))).unwrap().0;
                }
            };
            let job_none = job.is_none();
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
            if last_tick.elapsed() >= tick_every {
                last_tick = Instant::now();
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
            // only with no job waiting: a burst of jobs is not held up (a tick still comes every second)
            if job_none && last_quick.elapsed() >= QUICK && hooks.quick() {
                last_quick = Instant::now();
                let tip = core.tip.id;
                let quick = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hooks.on_quick(&mut core)));
                match quick {
                    Ok(Ok(())) => {}
                    Ok(Err(f)) => hooks.on_fault(&f),
                    Err(_) => hooks.on_fault(&Fault("a quick step of the core thread panicked".into())),
                }
                // a block found alone moved the tip: the readers hear of it at once; otherwise nothing they
                // see changed (no refresh every 50 ms while mining alone)
                if core.tip.id != tip {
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
