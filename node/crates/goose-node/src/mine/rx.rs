//! RandomX for mining and for the pool's share checks: one VM for each thread over a cache that is
//! built once (mine/rx.py).
//!
//! A miner hashes in fast mode (a 2 GiB dataset, built once for the key and shared by all its
//! threads) and falls back to light mode (256 MiB cache) when the memory is not there or when the
//! environment variable GOOSE_RANDOMX is `light`, or when the dataset does not fit in free memory
//! (GOOSE_RANDOMX=fast skips that check). Both give the same hashes. The dataset tries huge
//! pages first (a fifth to a third more hashes where the computer allows them) and uses normal memory
//! when it does not; GOOSE_RANDOMX_LARGE_PAGES=off skips them. The pool's share checks
//! stay in light mode. The core's own checks use `goose_rules::pow`, which keeps caches of its own, as
//! the Python reference does (two caches of 256 MiB for the tip's key while the node mines).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use goose_ffi::hw;
use goose_ffi::randomx::{self, Cache, Dataset, DatasetWatch, Pages, Vm};
use goose_rules::hash::Hash;
use goose_rules::params::{Params, POW_TEST};
use goose_rules::pow;

use crate::net::guard::log;

/// 07 §5: the data of epochs e - 1, e and e + 1.
pub const KEEP_KEYS: usize = 3;

/// The cache of one key, or why it could not be built; `None` while it is being built.
struct KeyData {
    key: Hash,
    got: Mutex<Option<Result<Cache, String>>>,
    cv: Condvar,
}

/// The caches of a process: at most KEEP_KEYS keys, each built once, in the background on request.
/// A key that falls out is freed when the last VM made from it is dropped (the cache is counted).
pub struct KeyStore {
    items: Mutex<Vec<Arc<KeyData>>>, // least recently used first
}

impl KeyStore {
    const fn new() -> KeyStore {
        KeyStore {
            items: Mutex::new(Vec::new()),
        }
    }

    fn entry(&self, key: &Hash) -> Arc<KeyData> {
        let mut g = self.items.lock().unwrap();
        if let Some(i) = g.iter().position(|d| &d.key == key) {
            let d = g.remove(i);
            g.push(d.clone());
            return d;
        }
        let d = Arc::new(KeyData {
            key: *key,
            got: Mutex::new(None),
            cv: Condvar::new(),
        });
        g.push(d.clone());
        while g.len() > KEEP_KEYS {
            g.remove(0);
        }
        drop(g);
        let b = d.clone();
        let spawned = std::thread::Builder::new().name("rx-build".into()).spawn(move || {
            // a panic in the build is an error too: whoever waits always wakes
            let r = std::panic::catch_unwind(|| Cache::new(randomx::recommended_flags(), &b.key))
                .unwrap_or(Err(randomx::Error::Cache))
                .map_err(|e| format!("{e:?}"));
            if let Err(e) = &r {
                log::error(&format!("RandomX data could not be built: {e}"));
            }
            *b.got.lock().unwrap() = Some(r);
            b.cv.notify_all();
        });
        if spawned.is_err() {
            *d.got.lock().unwrap() = Some(Err("no thread to build the RandomX data".into()));
        }
        d
    }

    /// Start building the cache of `key` in the background (nothing when it exists).
    pub fn prepare(&self, key: &Hash) {
        self.entry(key);
    }

    pub fn is_ready(&self, key: &Hash) -> bool {
        let g = self.items.lock().unwrap();
        g.iter()
            .find(|d| &d.key == key)
            .is_some_and(|d| matches!(*d.got.lock().unwrap(), Some(Ok(_))))
    }

    /// The cache of `key` (waits for the build). `None` when it could not be built.
    pub fn cache(&self, key: &Hash) -> Option<Cache> {
        let d = self.entry(key);
        let mut g = d.got.lock().unwrap();
        while g.is_none() {
            g = d.cv.wait(g).unwrap();
        }
        match g.as_ref().unwrap() {
            Ok(c) => Some(c.clone()),
            Err(_) => None,
        }
    }

    /// A VM over the cache of `key`. A VM is never shared between threads.
    pub fn vm(&self, key: &Hash) -> Result<Vm, String> {
        let c = self
            .cache(key)
            .ok_or_else(|| "RandomX data is not available".to_string())?;
        Vm::from_cache(&c).map_err(|e| format!("RandomX: could not create a VM ({e:?})"))
    }
}

pub static STORE: KeyStore = KeyStore::new();

/// The dataset of one key (fast mode), or why there is none; `None` while it is being built.
struct FastData {
    key: Hash,
    gen: u64,                            // classic_gen() when it was asked for
    at: Instant,                         // when the build was asked for
    got: Mutex<Option<Option<Dataset>>>, // Some(None): could not be built, use light mode
    cv: Condvar,
}

/// One dataset at a time: a new key replaces the old one (freed when its last VM is dropped).
struct FastStore {
    cur: Mutex<Option<Arc<FastData>>>,
}

static FAST: FastStore = FastStore { cur: Mutex::new(None) };
/// Held while a dataset is built: never two 2 GiB builds at once.
static BUILD: Mutex<()> = Mutex::new(());

/// Fast mode is off when GOOSE_RANDOMX=light (tests), and when the 2 GiB dataset does not fit in the
/// memory that is free now (a dataset partly paged out to disk mines far slower than light mode).
/// GOOSE_RANDOMX=fast skips the memory check.
fn fast_wanted() -> bool {
    std::env::var("GOOSE_RANDOMX").map_or(true, |v| v != "light")
}

/// Checked just before a dataset is built (the old one already let go), never while one is in use:
/// the dataset's own 2 GiB would make the memory look short.
fn fast_fits_now() -> bool {
    if classic() || std::env::var("GOOSE_RANDOMX").is_ok_and(|v| v == "fast") {
        return true;
    }
    let fits = hw::fast_mode_fits(&hw::memory());
    if !fits {
        log_once(
            &LOW_MEMORY_LOGGED,
            "RandomX: too little free memory for fast mode (about 3 GB needed): mining in light mode",
        );
    }
    fits
}

/// Huge pages are tried unless GOOSE_RANDOMX_LARGE_PAGES=off, classic mining is on, or the computer has
/// under 6 GB of memory (2 GiB the system can never page out would squeeze every other program).
fn large_pages_wanted() -> bool {
    !classic()
        && std::env::var("GOOSE_RANDOMX_LARGE_PAGES").map_or(true, |v| v != "off")
        && hw::huge_pages_suit(&hw::memory())
}

static CLASSIC: AtomicBool = AtomicBool::new(false);
static CLASSIC_GEN: AtomicU64 = AtomicU64::new(0);
static PIPELINING: AtomicBool = AtomicBool::new(true);
/// What the newest dataset got: 0 none yet or light mode, 1 normal memory, 2 transparent huge pages, 3 huge pages.
static PAGES_NOW: AtomicU8 = AtomicU8::new(0);
static BUILDS: AtomicU64 = AtomicU64::new(0);

/// Classic mining: mine as wallet 1.0.0 did, for a computer where the newer ways do not help. No huge
/// pages, no free-memory check before fast mode, no pipelined hashing, and the dataset is kept while the
/// program runs. The mining threads switch over at once (the dataset is built again).
pub fn set_classic(on: bool) {
    if CLASSIC.swap(on, Ordering::SeqCst) != on {
        CLASSIC_GEN.fetch_add(1, Ordering::SeqCst);
        if !on {
            release_unused_dataset(); // a dataset classic mining kept is let go once unused again
        }
    }
}

pub fn classic() -> bool {
    CLASSIC.load(Ordering::SeqCst)
}

/// Changes each time classic mining is switched: a mining thread that saw another number makes a new VM.
pub fn classic_gen() -> u64 {
    CLASSIC_GEN.load(Ordering::SeqCst)
}

/// Pipelined hashing on or off (the speed test's choice, issue 139). The threads switch within one hash
/// and keep their VMs and the dataset. Classic mining never pipelines.
pub fn set_pipelining(on: bool) {
    PIPELINING.store(on, Ordering::SeqCst);
}

/// Hashes are pipelined: the end of one overlaps the start of the next.
pub fn pipelining() -> bool {
    !classic() && PIPELINING.load(Ordering::SeqCst)
}

/// The memory of the newest dataset: "huge pages", "transparent huge pages", "normal memory", or `None`
/// (no dataset yet, or light mode). For the speed test's result line.
pub fn pages_now() -> Option<&'static str> {
    match PAGES_NOW.load(Ordering::SeqCst) {
        3 => Some("huge pages"),
        2 => Some("transparent huge pages"),
        1 => Some("normal memory"),
        _ => None,
    }
}

/// CPU seconds used so far by every program (all cores added up) and by this one (goose_ffi::hw::cpu_times),
/// for the speed test: what other programs used in a window is the difference.
pub fn cpu_times() -> Option<(f64, f64)> {
    hw::cpu_times().map(|c| (c.all_busy, c.own))
}

/// How many datasets were built (or tried) so far: the speed test drops a window in which one was.
pub fn dataset_builds() -> u64 {
    BUILDS.load(Ordering::SeqCst)
}

static LOW_MEMORY_LOGGED: AtomicBool = AtomicBool::new(false);

fn log_once(flag: &AtomicBool, line: &str) {
    if !flag.swap(true, Ordering::Relaxed) {
        log::info(line);
    }
}

/// What this computer offers for mining, and the best way to mine on it.
#[derive(Clone, Debug)]
pub struct Profile {
    pub cpu: hw::Cpu,
    pub memory: hw::Memory,
    /// The thread count that gives the most hashes (one per 2 MiB of CPU cache), at most `cap`;
    /// `cap` when the cache size is unknown.
    pub best_threads: usize,
    /// Fast mode (the 2 GiB dataset) fits in free memory.
    pub fast: bool,
}

/// The mining profile of this computer, for a miner allowed at most `cap` threads.
pub fn profile(cap: usize) -> Profile {
    let (cpu, memory) = (hw::cpu(), hw::memory());
    let cap = cap.max(1);
    Profile {
        best_threads: hw::best_threads(&cpu, cap).unwrap_or(cap),
        fast: hw::fast_mode_fits(&memory),
        cpu,
        memory,
    }
}

/// How long a new dataset waits for the old one's memory to be let go (huge pages are few, two
/// datasets rarely fit in them, and the free-memory check must not count the old one). The mining threads drop their old VMs within one hash of a new job.
const OLD_DATASET_WAIT: Duration = Duration::from_secs(5);

/// The log line for a dataset's memory, with how to turn huge pages on when they are off.
fn pages_note(pages: Pages, asked: bool) -> &'static str {
    match pages {
        Pages::Large => "huge pages on",
        Pages::Transparent => "transparent huge pages asked of the kernel (vm.nr_hugepages >= 1100 for full huge pages, see docs/HUGE-PAGES.md)",
        Pages::Normal if !asked => "huge pages off (GOOSE_RANDOMX_LARGE_PAGES=off)",
        Pages::Normal if cfg!(windows) => "huge pages off: Windows refused large pages (this account needs \"Lock pages in memory\", or memory is fragmented; see docs/HUGE-PAGES.md)",
        Pages::Normal => "huge pages off (see docs/HUGE-PAGES.md to mine faster)",
    }
}

impl FastStore {
    /// The dataset of `key`: the first caller builds it (every core, a few seconds) while the others
    /// wait; `None` when it cannot be had.
    fn dataset(&self, key: &Hash) -> Option<Dataset> {
        let (d, old) = {
            let mut g = self.cur.lock().unwrap();
            match g.as_ref() {
                // a key that ended in light mode is tried again after a while: memory may have come free
                Some(d)
                    if &d.key == key && d.gen == classic_gen() && !(d.is_light() && d.at.elapsed() >= LIGHT_RETRY) =>
                {
                    (d.clone(), None)
                }
                _ => {
                    let d = Arc::new(FastData {
                        key: *key,
                        gen: classic_gen(),
                        at: Instant::now(),
                        got: Mutex::new(None),
                        cv: Condvar::new(),
                    });
                    let old = g.replace(d.clone());
                    (d, Some(old))
                }
            }
        };
        if let Some(old) = old {
            let built = STORE.cache(key).and_then(|c| {
                // one build at a time: an entry replaced while it was still being built (classic mining
                // switched mid-build) finishes first, and its memory is then waited for like any old one
                let _one = BUILD.lock().unwrap_or_else(|e| e.into_inner());
                BUILDS.fetch_add(1, Ordering::SeqCst);
                PAGES_NOW.store(0, Ordering::SeqCst); // light mode until a dataset is there
                let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
                let large = large_pages_wanted();
                wait_until_let_go(old.and_then(|o| o.watch()), OLD_DATASET_WAIT); // its memory is wanted back first
                if !fast_fits_now() {
                    return None;
                }
                let flags = randomx::recommended_flags() | if large { randomx::flag::LARGE_PAGES } else { 0 };
                let t = Instant::now();
                match std::panic::catch_unwind(|| Dataset::new(&c, flags, threads)) {
                    Ok(Ok(ds)) => {
                        let code = match ds.pages() {
                            Pages::Large => 3,
                            Pages::Transparent => 2,
                            Pages::Normal => 1,
                        };
                        PAGES_NOW.store(code, Ordering::SeqCst);
                        log::info(&format!(
                            "RandomX fast mode: dataset built in {:.1} s, {}",
                            t.elapsed().as_secs_f64(),
                            pages_note(ds.pages(), large)
                        ));
                        Some(ds)
                    }
                    other => {
                        log::error(&format!(
                            "RandomX fast mode is not available ({}): mining in light mode",
                            match other {
                                Ok(Err(e)) => format!("{e:?}"),
                                _ => "panic".to_string(),
                            }
                        ));
                        None
                    }
                }
            });
            *d.got.lock().unwrap() = Some(built);
            d.cv.notify_all();
        }
        let mut g = d.got.lock().unwrap();
        while g.is_none() {
            g = d.cv.wait(g).unwrap();
        }
        g.as_ref().unwrap().clone()
    }

    /// Let go of the dataset when no VM uses it any more (it is freed at once). The next mining VM
    /// builds it again. A dataset still being built, or still used by a VM, is kept.
    fn release_unused(&self) {
        let mut g = self.cur.lock().unwrap();
        // only this store holds the entry (no thread is between taking it and cloning its dataset)
        // and only the entry holds the dataset (no clone, no VM)
        let unused = g.as_ref().is_some_and(|d| {
            Arc::strong_count(d) == 1 && matches!(d.got.lock().unwrap().as_ref(), Some(Some(ds)) if ds.holders() == 1)
        });
        if unused {
            g.take();
            PAGES_NOW.store(0, Ordering::SeqCst);
        }
    }
}

impl FastData {
    /// Built, and ended in light mode (no dataset).
    fn is_light(&self) -> bool {
        matches!(*self.got.lock().unwrap(), Some(None))
    }

    /// A watch on this entry's dataset, when it has one.
    fn watch(&self) -> Option<DatasetWatch> {
        self.got.lock().unwrap().as_ref()?.as_ref().map(Dataset::watch)
    }
}

/// Waits, at most `limit`, until the memory `old` watches is freed. Nothing to wait for when `None`.
fn wait_until_let_go(old: Option<DatasetWatch>, limit: Duration) {
    let Some(old) = old else { return };
    let t = Instant::now();
    while old.in_use() && t.elapsed() < limit {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// How long an unused dataset is kept. Mining often stops for a moment (a preset, the schedule, a
/// restart of the pool session) and building the dataset again costs every core for seconds to minutes
/// on an older CPU; after this long it is let go.
const KEEP_UNUSED: Duration = Duration::from_secs(180);

/// How often a miner that fell back to light mode tries fast mode again (memory may have come free).
pub const LIGHT_RETRY: Duration = Duration::from_secs(300);

static RELEASE_PENDING: AtomicBool = AtomicBool::new(false);
/// When the last mining thread ended (`None` before any did).
static LAST_END: Mutex<Option<Instant>> = Mutex::new(None);

/// Called when a mining thread ends: once no mining VM has been left for [`KEEP_UNUSED`], let go of the
/// 2 GiB dataset instead of keeping it until mining starts again (in huge pages it is memory the system
/// cannot page out). Mining that starts again within that time uses the same dataset.
pub fn release_unused_dataset() {
    if classic() {
        return; // 1.0.0 kept the dataset while the program ran
    }
    *LAST_END.lock().unwrap() = Some(Instant::now());
    if RELEASE_PENDING.swap(true, Ordering::SeqCst) {
        return; // a check is already waiting: it waits on from this end
    }
    let spawned = std::thread::Builder::new().name("rx-release".into()).spawn(|| {
        // sleep until KEEP_UNUSED has passed since the latest end (a later end moves it on)
        loop {
            let since = LAST_END.lock().unwrap().map_or(KEEP_UNUSED, |t| t.elapsed());
            if since >= KEEP_UNUSED {
                break;
            }
            std::thread::sleep(KEEP_UNUSED - since);
        }
        RELEASE_PENDING.store(false, Ordering::SeqCst);
        if !classic() {
            FAST.release_unused();
        }
    });
    if spawned.is_err() {
        RELEASE_PENDING.store(false, Ordering::SeqCst);
        FAST.release_unused();
    }
}

impl KeyStore {
    /// A VM for mining over the data of `key`: fast mode when there is a dataset, else light mode.
    /// A VM is never shared between threads.
    pub fn mining_vm(&self, key: &Hash) -> Result<Vm, String> {
        if fast_wanted() {
            if let Some(ds) = FAST.dataset(key) {
                if let Ok(vm) = Vm::new_fast(&ds) {
                    return Ok(vm);
                }
            }
        }
        self.vm(key)
    }
}

/// A fixed number of VMs for checking hashes (07 §5, INTERFACE §6): the pool owns this many,
/// whatever the number of sessions. With the cheap test hash there is no VM.
pub struct Checker {
    params: Arc<Params>,
    n: usize,
    vms: Vec<(Hash, Vec<Vm>)>, // the oldest key first
    rr: usize,
    pub count: u64,
}

impl Checker {
    pub fn new(params: Arc<Params>, vms: usize) -> Checker {
        Checker {
            params,
            n: vms.max(1),
            vms: Vec::new(),
            rr: 0,
            count: 0,
        }
    }

    pub fn hash(&mut self, header: &[u8], height: u64) -> Result<Hash, String> {
        self.count += 1;
        let p = &self.params;
        if p.pow_algo == POW_TEST {
            return Ok(pow::pow_hash_at(p, header, height));
        }
        let key = pow::epoch_key(p, height);
        let i = match self.vms.iter().position(|(k, _)| *k == key) {
            Some(i) => i,
            None => {
                while self.vms.len() >= KEEP_KEYS {
                    self.vms.remove(0); // the oldest key's VMs go first
                }
                self.vms.push((key, Vec::new()));
                self.vms.len() - 1
            }
        };
        let row = &mut self.vms[i].1;
        if row.len() < self.n {
            row.push(STORE.vm(&key)?);
        }
        self.rr = (self.rr + 1) % row.len();
        Ok(row[self.rr].hash(header))
    }

    pub fn vm_count(&self) -> usize {
        self.vms.iter().map(|(_, r)| r.len()).sum()
    }
}
