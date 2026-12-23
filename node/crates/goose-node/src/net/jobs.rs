//! The one thread that owns the Core, and its queues (net/jobs.py).
//!
//! Every call that changes the Core or reads its store is a job of one of four classes, each with
//! its own bounded queue; a full queue refuses at once (`Busy`, answered 503 `busy`). The thread
//! takes the first job of the first class in the order CONTROL, BLOCKS, ENTRIES, READS, except that
//! every other job may be a turn out of this order: the classes whose first job has waited
//! STARVE_SECONDS take these turns round, the first waiting class among them. So whatever arrives and
//! whenever, a job with none before it in its class and no higher class waiting has the running job
//! and at most one more before it, and one that has waited STARVE_SECONDS the running job and at most
//! seven more. The thread also ticks the core once a second and refreshes what the answers that never
//! wait for it read.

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

#[derive(Default)]
struct Queues {
    q: [VecDeque<Job>; 4],
    stop: bool,
    /// The last job had a turn out of order: the next one is taken in order.
    in_order_next: bool,
    /// The class that had the last turn out of order (0: none yet).
    last_turn: usize,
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
            inner: Mutex::new(Queues::default()),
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
        // a job nobody waits for any more uses no turn
        for q in g.q.iter_mut() {
            while q.front().is_some_and(|j| j.cancelled.load(Ordering::SeqCst)) {
                q.pop_front();
            }
        }
        let first = (0..4).find(|&c| !g.q[c].is_empty())?;
        if !g.in_order_next {
            // these turns go round: READS, ENTRIES, BLOCKS, CONTROL, then READS again. The first waiting
            // class has its place too: a higher one may be back when the next job is taken in order
            for c in (1..=4).map(|k| (g.last_turn + 4 - k) % 4) {
                if g.q[c].front().is_some_and(|j| j.t0.elapsed().as_secs_f64() >= self.lim.starve_seconds) {
                    g.in_order_next = true;
                    g.last_turn = c;
                    return g.q[c].pop_front();
                }
            }
        }
        g.in_order_next = false;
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

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Class; 4] = [Class::Control, Class::Blocks, Class::Entries, Class::Reads];

    /// With 0 every waiting job counts as one that has waited long, so the order needs no clock.
    fn queues(starve_seconds: f64) -> Jobs {
        Jobs::new(NetLimits { starve_seconds, ..NetLimits::default() })
    }

    fn put_at(jobs: &Jobs, cls: Class, cancelled: bool, t0: Instant) {
        jobs.inner.lock().unwrap().q[cls as usize].push_back(Job {
            f: Box::new(|_| {}),
            cls,
            t0,
            cancelled: Arc::new(AtomicBool::new(cancelled)),
        });
    }

    fn put(jobs: &Jobs, cls: Class) {
        put_at(jobs, cls, false, Instant::now());
    }

    fn take(jobs: &Jobs) -> Option<Class> {
        jobs.pick(&mut jobs.inner.lock().unwrap()).map(|j| j.cls)
    }

    fn take_all(jobs: &Jobs) -> Vec<Class> {
        std::iter::from_fn(|| take(jobs)).collect()
    }

    // the same order as test_after_one_waiting_read_the_higher_classes_go_first_again in chain3
    #[test]
    fn after_one_waiting_read_the_higher_classes_go_first_again() {
        use Class::*;
        let jobs = queues(0.0);
        for _ in 0..6 {
            put(&jobs, Reads);
        }
        for cls in [Entries, Entries, Blocks, Blocks, Control] {
            put(&jobs, cls);
        }
        assert_eq!(
            take_all(&jobs),
            [Reads, Control, Entries, Blocks, Blocks, Entries, Reads, Reads, Reads, Reads, Reads]
        );
    }

    #[test]
    fn only_a_job_that_has_waited_long_goes_out_of_order() {
        use Class::*;
        let jobs = queues(2.0);
        put_at(&jobs, Reads, false, Instant::now().checked_sub(Duration::from_secs(3)).unwrap());
        put(&jobs, Reads);
        for _ in 0..3 {
            put(&jobs, Blocks);
        }
        assert_eq!(take_all(&jobs), [Reads, Blocks, Blocks, Blocks, Reads]);
    }

    #[test]
    fn a_job_nobody_waits_for_uses_no_turn() {
        use Class::*;
        let jobs = queues(0.0);
        for _ in 0..4 {
            put(&jobs, Reads);
        }
        for _ in 0..5 {
            put_at(&jobs, Blocks, true, Instant::now());
        }
        put(&jobs, Blocks);
        assert_eq!(take_all(&jobs), [Reads, Blocks, Reads, Reads, Reads]);
    }

    /// Whatever classes are flooded together, each one gets its turn: the first of them every other
    /// job at least, a lower one once in two jobs for every flooded class.
    #[test]
    fn the_longest_wait_of_each_class_is_a_few_jobs_whatever_is_flooded() {
        for mask in 1..16usize {
            let flooded: Vec<Class> = ALL.into_iter().filter(|&c| mask >> c as usize & 1 == 1).collect();
            let jobs = queues(0.0);
            for &c in &flooded {
                put(&jobs, c);
                put(&jobs, c);
            }
            let mut last = [0usize; 4];
            let mut longest = [0usize; 4];
            for n in 1..=600 {
                let c = take(&jobs).unwrap();
                put(&jobs, c); // the flood goes on
                longest[c as usize] = longest[c as usize].max(n - last[c as usize]);
                last[c as usize] = n;
            }
            for (i, &c) in flooded.iter().enumerate() {
                let c = c as usize;
                let wait = longest[c].max(600 - last[c]);
                let most = if flooded.len() == 1 {
                    1
                } else if i == 0 {
                    2
                } else {
                    2 * flooded.len()
                };
                println!("{flooded:?}: {:?} gets one job in at most {wait}", ALL[c]);
                assert!(wait <= most, "{flooded:?}: {:?} waited {wait} jobs, not {most}", ALL[c]);
            }
        }
    }

    // the same as test_a_payment_has_its_turn_while_jobs_of_a_higher_class_come_one_after_the_other in chain3
    #[test]
    fn a_payment_has_its_turn_while_jobs_of_a_higher_class_come_one_after_the_other() {
        for higher in [Class::Control, Class::Blocks] {
            let jobs = queues(0.0);
            for _ in 0..50 {
                put(&jobs, Class::Reads);
            }
            put(&jobs, Class::Entries);
            let mut order = vec![];
            while order.last() != Some(&Class::Entries) && order.len() < 50 {
                let taken = take(&jobs).unwrap();
                order.push(taken);
                // its caller sends the next one once it has the answer: while the job after it runs
                if taken != higher && jobs.inner.lock().unwrap().q[higher as usize].is_empty() {
                    put(&jobs, higher);
                }
            }
            assert!(order.len() <= 8, "{order:?}");
        }
    }

    /// The limits in the head of this file, for every way the other classes can come and go between two
    /// picks: each of them has no job, a new one, or one that has waited long.
    #[test]
    fn the_longest_wait_holds_whatever_arrives_between_two_jobs() {
        let long_ago = Instant::now().checked_sub(Duration::from_secs(3)).unwrap();
        for cls in ALL {
            let c = cls as usize;
            for (higher_come, most) in [(true, if c == 0 { 2 } else { 8 }), (false, 2)] {
                // the most jobs until the one of `cls` is taken, from every state of the turns
                let mut longest = [[0usize; 4]; 2];
                for _ in 0..20 {
                    let mut next = longest;
                    for (state, arrivals) in (0..8usize).flat_map(|s| (0..81usize).map(move |a| (s, a))) {
                        let jobs = queues(2.0);
                        for (i, other) in ALL.into_iter().enumerate().filter(|o| o.0 > c || (o.0 < c && higher_come)) {
                            match arrivals / 3usize.pow(i as u32) % 3 {
                                0 => {}
                                1 => put(&jobs, other),
                                _ => put_at(&jobs, other, false, long_ago),
                            }
                        }
                        put_at(&jobs, cls, false, long_ago);
                        let mut g = jobs.inner.lock().unwrap();
                        (g.in_order_next, g.last_turn) = (state / 4 == 1, state % 4);
                        let taken = jobs.pick(&mut g).unwrap().cls;
                        let more = if taken == cls { 0 } else { longest[g.in_order_next as usize][g.last_turn] };
                        let n = &mut next[state / 4][state % 4];
                        *n = (*n).max(1 + more);
                    }
                    longest = next;
                }
                let wait = longest.into_iter().flatten().max().unwrap();
                println!("{cls:?}, higher classes come: {higher_come}: one of the next {wait} jobs");
                assert!(wait <= most, "{cls:?}, higher classes come: {higher_come}: {wait} jobs, not {most}");
            }
        }
    }
}
