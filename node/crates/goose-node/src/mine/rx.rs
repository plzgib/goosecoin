//! RandomX for mining and for the pool's share checks: one VM for each thread over a cache that is
//! built once (mine/rx.py).
//!
//! A miner hashes in fast mode (a 2 GiB dataset, built once for the key and shared by all its
//! threads) and falls back to light mode (256 MiB cache) when the memory is not there or when the
//! environment variable GOOSE_RANDOMX is `light`. Both give the same hashes. The dataset tries huge
//! pages first (a fifth to a third more hashes where the computer allows them) and uses normal memory
//! when it does not; GOOSE_RANDOMX_LARGE_PAGES=off skips them. The pool's share checks
//! stay in light mode. The core's own checks use `goose_rules::pow`, which keeps caches of its own, as
//! the Python reference does (two caches of 256 MiB for the tip's key while the node mines).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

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
    at: Instant, // when the build was asked for
    got: Mutex<Option<Result<Cache, String>>>,
    cv: Condvar,
}

/// How long a cache that could not be built is kept before the next request builds it again
/// (memory may have come free).
const CACHE_RETRY: Duration = Duration::from_secs(30);

/// The caches of a process: at most KEEP_KEYS keys, each built once, in the background on request.
/// A key that falls out is freed when the last VM made from it is dropped (the cache is counted).
pub struct KeyStore {
    items: Mutex<Vec<Arc<KeyData>>>, // least recently used first
    retry: Duration,                 // how long a failed build is kept
}

impl KeyStore {
    const fn new(retry: Duration) -> KeyStore {
        KeyStore {
            items: Mutex::new(Vec::new()),
            retry,
        }
    }

    fn entry(&self, key: &Hash) -> Arc<KeyData> {
        let mut g = self.items.lock().unwrap();
        if let Some(i) = g.iter().position(|d| &d.key == key) {
            let d = g.remove(i);
            // a build that failed long enough ago is replaced by a new one
            let stale = d.at.elapsed() >= self.retry && matches!(*d.got.lock().unwrap(), Some(Err(_)));
            if !stale {
                g.push(d.clone());
                return d;
            }
        }
        let d = Arc::new(KeyData {
            key: *key,
            at: Instant::now(),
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
            d.cv.notify_all(); // a caller already waiting on it must not hang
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

pub static STORE: KeyStore = KeyStore::new(CACHE_RETRY);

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

/// Fast mode is off when GOOSE_RANDOMX=light (low memory, tests).
fn fast_wanted() -> bool {
    std::env::var("GOOSE_RANDOMX").map_or(true, |v| v != "light")
}

/// Huge pages are tried unless GOOSE_RANDOMX_LARGE_PAGES=off or classic mining is on.
fn large_pages_wanted() -> bool {
    !classic() && std::env::var("GOOSE_RANDOMX_LARGE_PAGES").map_or(true, |v| v != "off")
}

static CLASSIC: AtomicBool = AtomicBool::new(false);
static CLASSIC_GEN: AtomicU64 = AtomicU64::new(0);
/// Last dataset pages and whether huge pages were asked for. None until a dataset is built.
static LAST_PAGES: Mutex<Option<(Pages, bool)>> = Mutex::new(None);

/// Classic mining: mine as wallet 1.0.0 did, for a computer where the newer ways do not help. No huge
/// pages, no pipelined hashing, and the dataset is kept while the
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

/// How long a new dataset waits for the old one's memory to be let go (huge pages are few, and two
/// datasets rarely fit in them). The mining threads drop their old VMs within one hash of a new job.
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

fn note_pages(pages: Pages, asked: bool) {
    *LAST_PAGES.lock().unwrap_or_else(|e| e.into_inner()) = Some((pages, asked));
}

/// What the Mine tab shows beside the thread count: `on`, `off`, `unavailable` or `unknown`, and advice.
/// The wallet never turns huge pages on or off by itself.
pub fn huge_pages() -> (&'static str, &'static str) {
    match *LAST_PAGES.lock().unwrap_or_else(|e| e.into_inner()) {
        None => (
            "unknown",
            "Start mining to see whether this PC gave huge pages. The wallet does not change that.",
        ),
        Some((Pages::Large, _)) => ("on", "Huge pages are on. Nothing to change."),
        Some((Pages::Transparent, _)) => (
            "on",
            "The kernel was asked for transparent huge pages. Full huge pages need reserved pages; see docs/HUGE-PAGES.md. The wallet does not change that.",
        ),
        Some((Pages::Normal, false)) => (
            "off",
            "Huge pages were not asked for (classic mining, or GOOSE_RANDOMX_LARGE_PAGES=off). The wallet does not turn them on.",
        ),
        Some((Pages::Normal, true)) if cfg!(windows) => (
            "unavailable",
            "Windows refused large pages. This account needs Lock pages in memory, or memory is fragmented. The wallet does not change system policy. See docs/HUGE-PAGES.md.",
        ),
        Some((Pages::Normal, true)) => (
            "unavailable",
            "This PC did not give huge pages. The wallet does not change system settings. See docs/HUGE-PAGES.md.",
        ),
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
                let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
                let large = large_pages_wanted();
                wait_until_let_go(old.and_then(|o| o.watch()), OLD_DATASET_WAIT); // its memory is wanted back first
                let flags = randomx::recommended_flags() | if large { randomx::flag::LARGE_PAGES } else { 0 };
                let t = Instant::now();
                match std::panic::catch_unwind(|| Dataset::new(&c, flags, threads)) {
                    Ok(Ok(ds)) => {
                        note_pages(ds.pages(), large);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A store that already holds a failed build of `key`.
    fn failed(retry: Duration, key: Hash) -> (KeyStore, Arc<KeyData>) {
        let store = KeyStore::new(retry);
        let d = Arc::new(KeyData {
            key,
            at: Instant::now(),
            got: Mutex::new(Some(Err("no memory".into()))),
            cv: Condvar::new(),
        });
        store.items.lock().unwrap().push(d.clone());
        (store, d)
    }

    #[test]
    fn failed_build_is_tried_again_once_it_is_old_enough() {
        let key = [7u8; 32];
        let (store, old) = failed(Duration::ZERO, key);
        assert!(store.cache(&key).is_some(), "the failed entry was not built again");
        assert!(!Arc::ptr_eq(&old, &store.entry(&key)));
        assert!(store.is_ready(&key));
    }

    #[test]
    fn fresh_failed_build_is_not_tried_again() {
        let key = [8u8; 32];
        let (store, old) = failed(Duration::from_secs(3600), key);
        assert!(store.cache(&key).is_none());
        assert!(Arc::ptr_eq(&old, &store.entry(&key)));
        assert_eq!(store.items.lock().unwrap().len(), 1);
    }
}
