//! The GPU work dial (30 to 100 percent): how much of the time Kessler's science program runs.
//!
//! BOINC has no limit for the GPU alone. Its CPU-time limit does not slow a GPU task, and switching its GPU
//! mode on and off restarts the task from nothing (a task needs about a minute to save its first checkpoint).
//! So the wallet freezes and thaws the science program itself, once a second: below 100 percent it runs for
//! `pct` of every second and rests for the rest. The program stays in memory, nothing is lost, and no admin
//! rights are needed. Windows (suspend and resume) and Linux (SIGSTOP and SIGCONT); elsewhere the dial is kept but
//! changes nothing (`LIVE`).
//!
//! Safety, in order of importance:
//! - It only ever slows science down. It never starts it, never gives BOINC's GPU back, and never ends a pause:
//!   the science look sets the target to 100 (everything thawed) whenever science is not running or held.
//! - Everything it froze is thawed at 100 percent, on every look that finds science off, paused or held, at
//!   quit, and if its worker thread dies. Before each round it writes what it is about to freeze to a small file
//!   in the data folder (`gpu-work.frozen`), and the next start thaws exactly those programs (checked by their
//!   start time, so a reused process number is never touched) and nothing else: a suspension BOINC or the person
//!   made is never undone. A wallet's own bundled client dies with the wallet (its job object); an installed
//!   BOINC's programs stay frozen, at most for a rest, until the wallet is started again.
//! - It touches only programs started by the wallet's own science client (below its process, started after it),
//!   never the client itself and never the person's own installed BOINC or another wallet's.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Does the dial change anything on this PC?
pub const LIVE: bool = cfg!(any(windows, target_os = "linux"));
/// One slice: the program runs `pct` percent of this and rests for the rest.
pub const PERIOD: Duration = Duration::from_millis(1000);
/// What a round froze, for the next start (in the data folder).
const JOURNAL: &str = "gpu-work.frozen";

/// A science program: its process number and when it started (a reused number never matches).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prog {
    pub pid: u32,
    pub started: u64,
}

/// Who can freeze and thaw the science programs (the PC's processes; a stand-in in tests).
pub trait Freezer: Send + 'static {
    /// The science programs now: everything started below process `root` (the wallet's own client), never the
    /// client itself.
    fn programs(&mut self, root: u32) -> Vec<Prog>;
    /// True when it is frozen now (held until `thaw`).
    fn freeze(&mut self, p: Prog) -> bool;
    /// Gives it back; a program that is gone, or is not the one `p` names, is left alone.
    fn thaw(&mut self, p: Prog);
}

/// (run, rest) for a percentage; 100 or more never rests.
pub fn slice(pct: u64, period: Duration) -> (Duration, Duration) {
    let p = pct.clamp(30, 100) as u32;
    let run = period * p / 100;
    (run, period - run)
}

struct Shared {
    pct: u64,          // 100: nothing frozen
    root: Option<u32>, // the wallet's own client; None: nothing to freeze
    stop: bool,
}

type Sync2 = Arc<(Mutex<Shared>, Condvar)>;

pub struct Throttle {
    shared: Sync2,
    worker: Option<JoinHandle<()>>,
    /// A freeze that did not work (BOINC runs for another account): the dial then changes nothing.
    failed: Arc<AtomicBool>,
}

/// Shared cap on frozen and journalled processes so recovery can always thaw every frozen entry.
const MAX_JOURNAL_PROGS: usize = 256;

fn read_journal(path: &Path) -> Vec<Prog> {
    let Ok(t) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    t.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some(Prog {
                pid: w.next()?.parse().ok()?,
                started: w.next()?.parse().ok()?,
            })
        })
        .take(MAX_JOURNAL_PROGS)
        .collect()
}

impl Throttle {
    /// The real one for this PC, keeping its journal in `data`.
    #[allow(clippy::default_constructed_unit_structs)] // a unit struct off Windows, a map on it
    pub fn new(data: &Path) -> Throttle {
        Throttle::with(sys::Programs::default(), PERIOD, Some(data.join(JOURNAL)))
    }

    /// Thaws what the journal says a killed wallet left frozen (and nothing else), then starts the worker.
    pub fn with<F: Freezer>(mut f: F, period: Duration, journal: Option<PathBuf>) -> Throttle {
        if let Some(j) = &journal {
            for p in read_journal(j) {
                f.thaw(p);
            }
            let _ = std::fs::remove_file(j);
        }
        let shared: Sync2 = Arc::new((
            Mutex::new(Shared {
                pct: 100,
                root: None,
                stop: false,
            }),
            Condvar::new(),
        ));
        let failed = Arc::new(AtomicBool::new(false));
        let w = Worker {
            f,
            shared: shared.clone(),
            period,
            journal,
            frozen: Vec::new(),
            failed: failed.clone(),
        };
        let worker = std::thread::Builder::new()
            .name("gpu-work".into())
            .spawn(move || w.run())
            .ok();
        Throttle { shared, worker, failed }
    }

    /// Does the dial change something now (false after a freeze failed)?
    pub fn working(&self) -> bool {
        LIVE && !self.failed.load(Ordering::SeqCst)
    }

    /// 100 (or no client of the wallet's own) thaws everything at once; below that the slices start (or change)
    /// at the next one.
    pub fn set(&self, pct: u64, root: Option<u32>) {
        let (m, c) = &*self.shared;
        let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
        let pct = if root.is_some() { pct.clamp(30, 100) } else { 100 };
        if g.pct != pct || g.root != root {
            g.pct = pct;
            g.root = root;
            c.notify_all();
        }
    }

    /// Thaws everything and ends the worker (quitting).
    pub fn release(&mut self) {
        {
            let (m, c) = &*self.shared;
            let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
            g.stop = true;
            c.notify_all();
        }
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

impl Drop for Throttle {
    fn drop(&mut self) {
        self.release();
    }
}

struct Worker<F: Freezer> {
    f: F,
    shared: Sync2,
    period: Duration,
    journal: Option<PathBuf>,
    frozen: Vec<Prog>,
    failed: Arc<AtomicBool>,
}

impl<F: Freezer> Worker<F> {
    /// Waits for `d`, or less when something changed. True: stop, or the target changed.
    fn wait(&self, d: Duration, pct: u64, root: Option<u32>) -> bool {
        let (m, c) = &*self.shared;
        let g = m.lock().unwrap_or_else(|e| e.into_inner());
        let (g, _) = c
            .wait_timeout_while(g, d, |s| !s.stop && s.pct == pct && s.root == root)
            .unwrap_or_else(|e| e.into_inner());
        g.stop || g.pct != pct || g.root != root
    }

    fn thaw_all(&mut self) {
        for p in std::mem::take(&mut self.frozen) {
            self.f.thaw(p);
        }
        if let Some(j) = &self.journal {
            let _ = std::fs::remove_file(j);
        }
    }

    fn freeze_round(&mut self, root: u32) {
        let mut progs = self.f.programs(root);
        if progs.is_empty() {
            return;
        }
        progs.truncate(MAX_JOURNAL_PROGS);
        if let Some(j) = &self.journal {
            // before anything is frozen: a wallet killed now is still thawed by the next start; write
            // atomically so a crash mid-rewrite never truncates an existing recovery journal, and if the
            // write fails refuse to SIGSTOP children so none can be stranded.
            let t: String = progs.iter().map(|p| format!("{} {}\n", p.pid, p.started)).collect();
            if goose_update::save(j, t.as_bytes()).is_err() {
                self.failed.store(true, Ordering::SeqCst);
                return;
            }
        }
        let (mut tried, mut done) = (0, 0);
        for p in progs {
            tried += 1;
            if self.f.freeze(p) {
                self.frozen.push(p);
                done += 1;
            }
        }
        if done == 0 {
            if let Some(j) = &self.journal {
                let _ = std::fs::remove_file(j);
            }
        }
        // A program that ended between the look and the freeze is no failure: only a round in which nothing
        // could be frozen says the dial changes nothing, and the next good round says it does again.
        if tried > 0 {
            self.failed.store(done == 0, Ordering::SeqCst);
        }
    }

    fn run(mut self) {
        loop {
            let (pct, root, stop) = {
                let g = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
                (g.pct, g.root, g.stop)
            };
            self.thaw_all();
            if stop {
                return;
            }
            let Some(root) = root.filter(|_| pct < 100) else {
                self.wait(self.period * 10, pct, root);
                continue;
            };
            let (run, rest) = slice(pct, self.period);
            if self.wait(run, pct, Some(root)) {
                continue;
            }
            self.freeze_round(root);
            self.wait(rest, pct, Some(root));
        }
    }
}

impl<F: Freezer> Drop for Worker<F> {
    /// Also when the worker dies on a panic: nothing stays frozen.
    fn drop(&mut self) {
        self.thaw_all();
    }
}

#[cfg(windows)]
mod sys {
    use super::{Freezer, Prog};
    use std::collections::HashMap;
    use std::ffi::c_void;

    type Handle = *mut c_void;

    #[repr(C)]
    struct Entry {
        size: u32,
        usage: u32,
        pid: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        base: i32,
        flags: u32,
        exe: [u16; 260],
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
        fn Process32FirstW(snap: Handle, e: *mut Entry) -> i32;
        fn Process32NextW(snap: Handle, e: *mut Entry) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn CloseHandle(h: Handle) -> i32;
        fn GetProcessTimes(
            h: Handle,
            created: *mut FileTime,
            exited: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn NtSuspendProcess(h: Handle) -> i32;
        fn NtResumeProcess(h: Handle) -> i32;
    }

    const SNAP_PROCESS: u32 = 0x2;
    const SUSPEND_RESUME: u32 = 0x0800;
    const QUERY_LIMITED: u32 = 0x1000;

    /// A process's start time, or None when it cannot be read.
    fn started(h: Handle) -> Option<u64> {
        let (mut c, mut x, mut k, mut u) = (
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
        );
        // SAFETY: a valid process handle and four FILETIME-sized out values
        let ok = unsafe { GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) };
        (ok != 0).then(|| ((c.high as u64) << 32) | c.low as u64)
    }

    /// (pid, parent, lower-case exe name) of every process.
    fn all() -> Vec<(u32, u32, String)> {
        let mut out = Vec::new();
        // SAFETY: a snapshot handle made and closed here; `Entry` is the layout of PROCESSENTRY32W
        unsafe {
            let s = CreateToolhelp32Snapshot(SNAP_PROCESS, 0);
            if s.is_null() || s as isize == -1 {
                return out;
            }
            let mut e: Entry = std::mem::zeroed();
            e.size = std::mem::size_of::<Entry>() as u32;
            let mut ok = Process32FirstW(s, &mut e);
            while ok != 0 {
                let n = e.exe.iter().position(|&c| c == 0).unwrap_or(e.exe.len());
                out.push((
                    e.pid,
                    e.parent,
                    String::from_utf16_lossy(&e.exe[..n]).to_ascii_lowercase(),
                ));
                ok = Process32NextW(s, &mut e);
            }
            CloseHandle(s);
        }
        out
    }

    /// The start time of a process by its number (opened and closed here).
    fn started_of(pid: u32) -> Option<u64> {
        // SAFETY: a handle opened for a query only, closed here
        unsafe {
            let h = OpenProcess(QUERY_LIMITED, 0, pid);
            if h.is_null() {
                return None;
            }
            let t = started(h);
            CloseHandle(h);
            t
        }
    }

    /// Frozen programs are held by handle from freeze to thaw: the number cannot mean another process meanwhile.
    #[derive(Default)]
    pub struct Programs {
        held: HashMap<u32, usize>,
    }

    impl Freezer for Programs {
        fn programs(&mut self, root: u32) -> Vec<Prog> {
            let all = all();
            // the client's own start time: a program that started before it is not its child (a reused number)
            let Some(t) = started_of(root) else { return Vec::new() };
            let mut found = vec![Prog { pid: root, started: t }];
            let mut out = Vec::new();
            let mut i = 0;
            while i < found.len() {
                let parent = found[i];
                for p in all.iter().filter(|p| p.1 == parent.pid && p.0 != parent.pid) {
                    if found.iter().any(|f| f.pid == p.0) || p.2.starts_with("boinc") || p.2 == "conhost.exe" {
                        continue;
                    }
                    if let Some(t) = started_of(p.0).filter(|&t| t >= parent.started) {
                        let c = Prog { pid: p.0, started: t };
                        found.push(c);
                        out.push(c);
                    }
                }
                i += 1;
            }
            out
        }

        fn freeze(&mut self, p: Prog) -> bool {
            if self.held.contains_key(&p.pid) {
                return true;
            }
            // SAFETY: a handle opened for suspend and resume (and its start time), kept until `thaw`
            unsafe {
                let h = OpenProcess(SUSPEND_RESUME | QUERY_LIMITED, 0, p.pid);
                if h.is_null() {
                    return false;
                }
                if started(h) != Some(p.started) || NtSuspendProcess(h) < 0 {
                    CloseHandle(h);
                    return false;
                }
                self.held.insert(p.pid, h as usize);
                true
            }
        }

        fn thaw(&mut self, p: Prog) {
            // SAFETY: the kept handle, or one opened here and checked against the start time; closed here
            unsafe {
                if let Some(h) = self.held.remove(&p.pid) {
                    let h = h as Handle;
                    NtResumeProcess(h);
                    CloseHandle(h);
                    return;
                }
                let h = OpenProcess(SUSPEND_RESUME | QUERY_LIMITED, 0, p.pid);
                if h.is_null() {
                    return;
                }
                if started(h) == Some(p.started) {
                    NtResumeProcess(h);
                }
                CloseHandle(h);
            }
        }
    }

    // SAFETY: the kept values are kernel handles used only by the worker that owns them
    unsafe impl Send for Programs {}
}

/// Linux: the science programs are the processes below the wallet's own client in `/proc`, frozen with SIGSTOP and
/// thawed with SIGCONT. A program is named by its process number and its start time (clock ticks since boot), so a
/// reused number is never touched.
#[cfg(target_os = "linux")]
mod sys {
    use super::{Freezer, Prog};

    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGSTOP: i32 = 19;
    const SIGCONT: i32 = 18;

    /// One process as `/proc/<pid>/stat` says: (parent, start time, name, state).
    pub(super) fn stat_of(pid: u32) -> Option<(u32, u64, String, char)> {
        stat_fields(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
    }

    /// The fields of a `stat` line. The name is in brackets and may hold spaces and brackets itself, so the line is
    /// cut at its LAST closing bracket: after it come the state (field 3), the parent (4) ... the start time (22).
    pub(super) fn stat_fields(line: &str) -> Option<(u32, u64, String, char)> {
        let open = line.find('(')?;
        let close = line.rfind(')')?;
        let name = line.get(open + 1..close)?.to_string();
        let rest: Vec<&str> = line.get(close + 1..)?.split_whitespace().collect();
        // rest[0] is the state (field 3): the parent is field 4 = rest[1], the start time field 22 = rest[19]
        Some((rest.get(1)?.parse().ok()?, rest.get(19)?.parse().ok()?, name, rest.first()?.chars().next()?))
    }

    #[derive(Default)]
    pub struct Programs;

    impl Freezer for Programs {
        fn programs(&mut self, root: u32) -> Vec<Prog> {
            // the client's own start time: a program that started before it is not its child (a reused number)
            let Some((_, t, _, _)) = stat_of(root) else { return Vec::new() };
            let all: Vec<(u32, u32, u64, String, char)> = std::fs::read_dir("/proc")
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    let pid = e.file_name().to_str()?.parse::<u32>().ok()?;
                    let (parent, started, name, state) = stat_of(pid)?;
                    Some((pid, parent, started, name, state))
                })
                .collect();
            let mut found = vec![Prog { pid: root, started: t }];
            let mut out = Vec::new();
            let mut i = 0;
            while i < found.len() {
                let parent = found[i];
                for p in all.iter().filter(|p| p.1 == parent.pid && p.0 != parent.pid) {
                    // the client's own helpers (`boinc...`) are never frozen, only the science programs
                    if found.iter().any(|f| f.pid == p.0) || p.3.starts_with("boinc") {
                        continue;
                    }
                    if p.2 >= parent.started {
                        let c = Prog { pid: p.0, started: p.2 };
                        found.push(c);
                        // a program that is stopped already (BOINC or the person did it) is left as it is, and so
                        // is never written to the journal: nothing of ours would be there to undo
                        if !matches!(p.4, 'T' | 't') {
                            out.push(c);
                        }
                    }
                }
                i += 1;
            }
            out
        }

        fn freeze(&mut self, p: Prog) -> bool {
            // SAFETY: `kill` with a valid signal; the program is checked against its start time first
            stat_of(p.pid).is_some_and(|(_, t, _, state)| t == p.started && !matches!(state, 'T' | 't')) && unsafe { kill(p.pid as i32, SIGSTOP) } == 0
        }

        fn thaw(&mut self, p: Prog) {
            if stat_of(p.pid).is_some_and(|(_, t, _, _)| t == p.started) {
                // SAFETY: as in `freeze`
                unsafe { kill(p.pid as i32, SIGCONT) };
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod sys {
    use super::{Freezer, Prog};

    #[derive(Default)]
    pub struct Programs;

    impl Freezer for Programs {
        fn programs(&mut self, _: u32) -> Vec<Prog> {
            Vec::new()
        }
        fn freeze(&mut self, _: Prog) -> bool {
            false
        }
        fn thaw(&mut self, _: Prog) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    #[derive(Clone, Default)]
    struct Fake {
        frozen: Arc<AtomicBool>,
        freezes: Arc<AtomicU64>,
        thawed: Arc<Mutex<Vec<Prog>>>,
        refuse: bool,
        refuse_pid: Option<u32>,
        two: bool,
        panic_on_freeze: bool,
    }
    impl Freezer for Fake {
        fn programs(&mut self, _: u32) -> Vec<Prog> {
            let mut v = vec![Prog { pid: 7, started: 99 }];
            if self.panic_on_freeze || self.two {
                v.push(Prog { pid: 8, started: 99 });
            }
            v
        }
        fn freeze(&mut self, p: Prog) -> bool {
            if self.panic_on_freeze && p.pid == 8 {
                panic!("a worker that dies with the first program frozen");
            }
            if self.refuse || self.refuse_pid == Some(p.pid) {
                return false;
            }
            self.freezes.fetch_add(1, Ordering::SeqCst);
            self.frozen.store(true, Ordering::SeqCst);
            true
        }
        fn thaw(&mut self, p: Prog) {
            self.thawed.lock().unwrap().push(p);
            self.frozen.store(false, Ordering::SeqCst);
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("goose-throttle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_stat_line_is_read_whatever_the_program_is_called() {
        let l = "4242 (my (odd) name) S 17 4242 4242 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 987654 1000 100 18446744073709551615";
        assert_eq!(sys::stat_fields(l), Some((17, 987654, "my (odd) name".to_string(), 'S')));
        assert_eq!(sys::stat_fields("garbage"), None);
        assert!(sys::stat_of(std::process::id()).is_some());
    }

    /// The real freezer on real processes: a shell loop below a stand-in client is frozen and thawed; the client
    /// itself and a `boinc...` helper are never touched.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_below_the_client_is_stopped_and_continued_and_the_client_is_left_alone() {
        use std::process::{Command, Stdio};
        // the stand-in client: a shell that runs a busy child
        let client = Command::new("sh").args(["-c", "sleep 30 & while :; do :; done"]).stdout(Stdio::null()).spawn().unwrap();
        // whatever happens in the test, nothing is left stopped or running
        struct Cleanup(std::process::Child);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = Command::new("pkill").args(["-CONT", "-P", &self.0.id().to_string()]).status();
                let _ = Command::new("pkill").args(["-9", "-P", &self.0.id().to_string()]).status();
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let client = Cleanup(client);
        let cid = client.0.id();
        std::thread::sleep(Duration::from_millis(300));
        let mut f = sys::Programs;
        let progs = f.programs(cid);
        assert!(!progs.is_empty(), "the child is found");
        assert!(progs.iter().all(|p| p.pid != cid), "never the client itself");
        for p in &progs {
            assert!(f.freeze(*p));
        }
        std::thread::sleep(Duration::from_millis(100));
        let state = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap().rsplit(") ").next().unwrap().chars().next().unwrap();
        assert!(progs.iter().all(|p| state(p.pid) == 'T'), "stopped");
        assert_ne!(state(cid), 'T', "the client keeps running");
        for p in &progs {
            f.thaw(*p);
        }
        std::thread::sleep(Duration::from_millis(100));
        assert!(progs.iter().all(|p| state(p.pid) != 'T'), "continued");
        // a number that is not the program it was (wrong start time) is not touched
        let wrong = Prog { pid: progs[0].pid, started: progs[0].started + 1 };
        assert!(!f.freeze(wrong));
        // a program stopped by someone else is neither listed (so never journalled) nor frozen, so never continued
        let _ = Command::new("kill").arg("-STOP").arg(progs[0].pid.to_string()).status();
        std::thread::sleep(Duration::from_millis(100));
        assert!(f.programs(cid).iter().all(|p| p.pid != progs[0].pid), "an already stopped program is left alone");
        assert!(!f.freeze(progs[0]));
    }

    #[test]
    fn a_slice_runs_the_asked_share_of_every_second() {
        let s = Duration::from_millis(1000);
        assert_eq!(slice(100, s), (s, Duration::ZERO));
        assert_eq!(slice(60, s), (Duration::from_millis(600), Duration::from_millis(400)));
        assert_eq!(slice(30, s).0, Duration::from_millis(300));
        assert_eq!(slice(5, s).0, Duration::from_millis(300)); // never below the dial's lowest
        assert_eq!(slice(500, s).1, Duration::ZERO);
    }

    #[test]
    fn nothing_is_frozen_at_100_and_everything_is_thawed_at_quit() {
        let f = Fake::default();
        let mut t = Throttle::with(f.clone(), Duration::from_millis(40), None);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(f.freezes.load(Ordering::SeqCst), 0, "100 percent never freezes");
        t.set(30, Some(1));
        // polled, not a fixed sleep: a busy runner (a Mac CI machine) can be slow to run the worker
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while f.freezes.load(Ordering::SeqCst) < 3 && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(f.freezes.load(Ordering::SeqCst) >= 3, "30 percent freezes in slices");
        t.set(100, Some(1)); // back to 100 at any moment: thawed at once
        std::thread::sleep(Duration::from_millis(100));
        assert!(!f.frozen.load(Ordering::SeqCst));
        t.set(30, Some(1));
        std::thread::sleep(Duration::from_millis(100));
        t.release(); // quit, whatever moment it falls in
        assert!(!f.frozen.load(Ordering::SeqCst));
        let n = f.freezes.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(f.freezes.load(Ordering::SeqCst), n, "nothing freezes after quit");
    }

    #[test]
    fn without_the_wallets_own_client_nothing_is_ever_frozen() {
        let f = Fake::default();
        let t = Throttle::with(f.clone(), Duration::from_millis(40), None);
        t.set(30, None); // an installed BOINC, or none: the dial never touches it
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(f.freezes.load(Ordering::SeqCst), 0);
        t.set(30, Some(1));
        std::thread::sleep(Duration::from_millis(150));
        assert!(f.freezes.load(Ordering::SeqCst) > 0);
        t.set(30, None); // the client went away: thawed
        std::thread::sleep(Duration::from_millis(100));
        assert!(!f.frozen.load(Ordering::SeqCst));
    }

    #[test]
    fn a_start_thaws_only_what_the_journal_says_a_killed_wallet_froze() {
        let d = tmp("journal");
        // no journal: nothing is thawed (a suspension BOINC or the person made is none of the wallet's business)
        let f = Fake::default();
        drop(Throttle::with(
            f.clone(),
            Duration::from_millis(40),
            Some(d.join(JOURNAL)),
        ));
        assert!(f.thawed.lock().unwrap().is_empty());
        // a journal from a killed wallet: exactly those programs, then the file is gone
        std::fs::write(d.join(JOURNAL), "41 1000\n42 2000\nnot a line\n").unwrap();
        let f = Fake::default();
        let t = Throttle::with(f.clone(), Duration::from_millis(40), Some(d.join(JOURNAL)));
        assert_eq!(
            *f.thawed.lock().unwrap(),
            vec![Prog { pid: 41, started: 1000 }, Prog { pid: 42, started: 2000 }]
        );
        assert!(!d.join(JOURNAL).exists());
        drop(t);
    }

    #[test]
    fn what_is_about_to_freeze_is_written_down_first_and_cleared_when_thawed() {
        let d = tmp("round");
        let f = Fake::default();
        let mut t = Throttle::with(f.clone(), Duration::from_millis(60), Some(d.join(JOURNAL)));
        t.set(30, Some(1));
        std::thread::sleep(Duration::from_millis(200));
        assert!(f.freezes.load(Ordering::SeqCst) > 0);
        t.release();
        assert!(!f.frozen.load(Ordering::SeqCst));
        assert!(
            !d.join(JOURNAL).exists(),
            "nothing is frozen, so nothing is written down"
        );
    }

    #[test]
    fn a_refused_freeze_is_reported_and_a_dead_worker_leaves_nothing_frozen() {
        let f = Fake {
            refuse: true,
            ..Fake::default()
        };
        let mut t = Throttle::with(f.clone(), Duration::from_millis(40), None);
        assert!(t.working() == LIVE);
        t.set(30, Some(1));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!t.working(), "a freeze that did not work: the dial changes nothing");
        t.release();
        // one program gone between the look and the freeze, the other frozen: no failure; and a failed round heals
        let f = Fake {
            refuse_pid: Some(7),
            two: true,
            ..Fake::default()
        };
        let t = Throttle::with(f.clone(), Duration::from_millis(40), None);
        t.set(30, Some(1));
        std::thread::sleep(Duration::from_millis(250));
        assert!(t.working() == LIVE, "one frozen program in the round is enough");
        // a worker that panics while a program is frozen thaws it on the way out
        let f = Fake {
            panic_on_freeze: true,
            ..Fake::default()
        };
        let t = Throttle::with(f.clone(), Duration::from_millis(40), None);
        t.set(30, Some(1));
        std::thread::sleep(Duration::from_millis(250));
        assert!(!f.frozen.load(Ordering::SeqCst));
        drop(t);
    }

    #[test]
    fn failed_journal_write_refuses_to_freeze_children() {
        let d = tmp("bad-journal");
        // Point the journal at an existing directory so saving it fails.
        let bad_journal = d.join("journal-is-a-dir");
        std::fs::create_dir_all(&bad_journal).unwrap();
        let f = Fake::default();
        let mut t = Throttle::with(f.clone(), Duration::from_millis(40), Some(bad_journal));
        t.set(30, Some(1));
        // Poll the underlying failure flag with a bounded deadline (busy CI runners can be slow,
        // and `working()` is always false on macOS where `LIVE` is false).
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !t.failed.load(Ordering::SeqCst) && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(t.failed.load(Ordering::SeqCst), "journal write failure must set failed flag");
        assert_eq!(f.freezes.load(Ordering::SeqCst), 0, "must not freeze when journal write fails");
        assert!(!t.working(), "journal write failure must be reported");
        t.release();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn freeze_round_caps_progs_at_journal_recovery_limit() {
        #[derive(Clone, Default)]
        struct Many {
            frozen: Arc<Mutex<Vec<Prog>>>,
        }
        impl Freezer for Many {
            fn programs(&mut self, _: u32) -> Vec<Prog> {
                (1..=(MAX_JOURNAL_PROGS as u32 + 40))
                    .map(|pid| Prog { pid, started: 100 })
                    .collect()
            }
            fn freeze(&mut self, p: Prog) -> bool {
                self.frozen.lock().unwrap().push(p);
                true
            }
            fn thaw(&mut self, _: Prog) {}
        }

        let d = tmp("cap-journal");
        let journal = d.join("journal");
        let m = Many::default();
        let mut w = Worker {
            f: m.clone(),
            shared: Arc::new((
                Mutex::new(Shared { pct: 30, root: Some(1), stop: false }),
                Condvar::new(),
            )),
            period: Duration::from_millis(40),
            journal: Some(journal.clone()),
            frozen: Vec::new(),
            failed: Arc::new(AtomicBool::new(false)),
        };
        w.freeze_round(1);
        assert_eq!(m.frozen.lock().unwrap().len(), MAX_JOURNAL_PROGS);
        assert_eq!(w.frozen.len(), MAX_JOURNAL_PROGS);
        assert_eq!(read_journal(&journal).len(), MAX_JOURNAL_PROGS);
        let _ = std::fs::remove_dir_all(&d);
    }
}
