//! RandomX v1.2.1, light mode (256 MiB cache) as `chain/randomx.py` uses it for block verification, and
//! fast mode (a 2 GiB [`Dataset`]) for mining. Both give the same hashes.
//!
//! Thread-safety, as RandomX documents it:
//! * a [`Cache`] is read-only once built, so it can be shared between threads (`Send + Sync`);
//! * a [`Vm`] holds a mutable scratchpad and must be used by one thread at a time: it is `Send`
//!   (it can be moved to another thread) but not `Sync`. Make one `Vm` per thread.

use std::ffi::c_void;
use std::marker::PhantomData;
use std::os::raw::c_int;
use std::sync::Arc;

mod sys {
    use super::*;
    extern "C" {
        pub fn randomx_get_flags() -> c_int;
        pub fn randomx_alloc_cache(flags: c_int) -> *mut c_void;
        pub fn randomx_init_cache(cache: *mut c_void, key: *const c_void, key_size: usize);
        pub fn randomx_release_cache(cache: *mut c_void);
        pub fn randomx_create_vm(flags: c_int, cache: *mut c_void, dataset: *mut c_void) -> *mut c_void;
        pub fn randomx_destroy_vm(vm: *mut c_void);
        pub fn randomx_calculate_hash(vm: *mut c_void, input: *const c_void, len: usize, out: *mut c_void);
        pub fn randomx_alloc_dataset(flags: c_int) -> *mut c_void;
        pub fn randomx_dataset_item_count() -> std::os::raw::c_ulong;
        pub fn randomx_init_dataset(
            dataset: *mut c_void,
            cache: *mut c_void,
            start_item: std::os::raw::c_ulong,
            item_count: std::os::raw::c_ulong,
        );
        pub fn randomx_release_dataset(dataset: *mut c_void);
    }
}

/// RandomX flag bits (`randomx_flags` in `randomx.h`).
pub mod flag {
    pub const LARGE_PAGES: u32 = 1;
    pub const HARD_AES: u32 = 2;
    pub const FULL_MEM: u32 = 4;
    pub const JIT: u32 = 8;
}

/// Flags the CPU supports (JIT, hardware AES, Argon2 SIMD) minus large pages: the same as
/// `BASE_FLAGS` in `chain/randomx.py`. Probed at run time, so one binary suits any x86-64 CPU.
pub fn recommended_flags() -> u32 {
    // SAFETY: takes no arguments, only reads CPU feature bits.
    let f = unsafe { sys::randomx_get_flags() } as u32;
    f & !flag::LARGE_PAGES
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// `randomx_alloc_cache` returned null (no memory, or an unsupported flag such as JIT).
    Cache,
    /// `randomx_create_vm` returned null.
    Vm,
    /// `Cache::new` is light mode only: ask for a [`Dataset`] for fast mode.
    FullMemUnsupported,
    /// `randomx_alloc_dataset` returned null (not enough memory for the 2 GiB dataset).
    Dataset,
}

struct RawCache(*mut c_void);
// SAFETY: after `randomx_init_cache` the cache is never written again; RandomX VMs only read it.
unsafe impl Send for RawCache {}
unsafe impl Sync for RawCache {}
impl Drop for RawCache {
    fn drop(&mut self) {
        // SAFETY: the pointer came from `randomx_alloc_cache`, is non-null and is released once.
        unsafe { sys::randomx_release_cache(self.0) }
    }
}

/// A light-mode cache for one key. Cheap to clone (shared); freed when the last clone and
/// the last [`Vm`] made from it are gone.
#[derive(Clone)]
pub struct Cache {
    raw: Arc<RawCache>,
    flags: u32,
}

impl Cache {
    /// Build the cache for `key` (about 0.2 to 2 s, 256 MiB). `flags` should come from
    /// [`recommended_flags`]; `FULL_MEM` and `LARGE_PAGES` are refused/ignored here.
    pub fn new(flags: u32, key: &[u8]) -> Result<Cache, Error> {
        if flags & flag::FULL_MEM != 0 {
            return Err(Error::FullMemUnsupported);
        }
        let flags = flags & !flag::LARGE_PAGES;
        // SAFETY: plain allocation; null is checked below.
        let p = unsafe { sys::randomx_alloc_cache(flags as c_int) };
        if p.is_null() {
            return Err(Error::Cache);
        }
        let raw = RawCache(p); // from here on Drop releases it
                               // SAFETY: `p` is a live cache, `key` is a valid slice of `key.len()` bytes.
        unsafe { sys::randomx_init_cache(p, key.as_ptr().cast(), key.len()) };
        Ok(Cache {
            raw: Arc::new(raw),
            flags,
        })
    }
}

struct RawDataset(*mut c_void);
// SAFETY: after `randomx_init_dataset` has filled every item the dataset is never written again;
// RandomX VMs only read it.
unsafe impl Send for RawDataset {}
unsafe impl Sync for RawDataset {}
impl Drop for RawDataset {
    fn drop(&mut self) {
        // SAFETY: the pointer came from `randomx_alloc_dataset`, is non-null and is released once.
        unsafe { sys::randomx_release_dataset(self.0) }
    }
}

/// The 2 GiB dataset of one key, for fast mode (several times the hash rate of light mode, mining
/// only: block checks stay in light mode). Cheap to clone (shared); freed when the last clone and
/// the last [`Vm`] made from it are gone.
#[derive(Clone)]
pub struct Dataset {
    raw: Arc<RawDataset>,
    flags: u32,
}

/// Joins every started worker thread on drop so a caller's buffer cannot be freed while workers still run.
struct JoinAll(Vec<std::thread::JoinHandle<()>>);

impl Drop for JoinAll {
    fn drop(&mut self) {
        for h in self.0.drain(..) {
            let _ = h.join();
        }
    }
}

/// Runs `threads` worker closures with a fallible spawn, guaranteeing that every started worker is joined
/// before this function returns or unwinds (even on spawn failure or worker panic).
fn run_dataset_workers<S, F>(threads: usize, mut spawn_one: S, task: F) -> Result<(), Error>
where
    S: FnMut(usize, Box<dyn FnOnce() + Send>) -> std::io::Result<std::thread::JoinHandle<()>>,
    F: Fn(usize) + Send + Sync + 'static,
{
    let task = Arc::new(task);
    let mut workers = JoinAll(Vec::with_capacity(threads));
    for i in 0..threads {
        let t = task.clone();
        match spawn_one(i, Box::new(move || t(i))) {
            Ok(h) => workers.0.push(h),
            Err(_) => return Err(Error::Dataset), // `workers` drops and joins all 0..i before returning
        }
    }
    let mut ok = true;
    for h in workers.0.drain(..) {
        if h.join().is_err() {
            ok = false;
        }
    }
    if ok {
        Ok(())
    } else {
        Err(Error::Dataset)
    }
}

impl Dataset {
    /// Build the dataset for the key of `cache`, using `threads` threads (a few seconds with all of
    /// a PC's cores). `Err(Error::Dataset)` when the memory is not there: the caller falls back to
    /// light mode. `flags` as for [`Cache::new`].
    pub fn new(cache: &Cache, flags: u32, threads: usize) -> Result<Dataset, Error> {
        let flags = (flags & !flag::LARGE_PAGES) & !flag::FULL_MEM;
        // SAFETY: plain allocation; null is checked below.
        let p = unsafe { sys::randomx_alloc_dataset((flags | flag::FULL_MEM) as c_int) };
        if p.is_null() {
            return Err(Error::Dataset);
        }
        let raw = RawDataset(p); // declared first so it drops only AFTER every worker has joined
                                 // SAFETY: takes no arguments.
        let items = unsafe { sys::randomx_dataset_item_count() } as u64;
        let threads = (threads.max(1) as u64).min(items);
        let per = items / threads;
        let cache_ptr = cache.raw.0 as usize;
        let data_ptr = p as usize;
        run_dataset_workers(
            threads as usize,
            |i, f| std::thread::Builder::new().name(format!("rx-init-{i}")).spawn(f),
            move |i| {
                let i = i as u64;
                let start = i * per;
                let count = if i + 1 == threads { items - start } else { per };
                // SAFETY: `cache` is borrowed read-only until `run_dataset_workers` joins every thread;
                // `raw` outlives `run_dataset_workers` on all return and unwind paths; item ranges do not overlap.
                unsafe {
                    sys::randomx_init_dataset(
                        data_ptr as *mut c_void,
                        cache_ptr as *mut c_void,
                        start as std::os::raw::c_ulong,
                        count as std::os::raw::c_ulong,
                    )
                }
            },
        )?;
        Ok(Dataset {
            raw: Arc::new(raw),
            flags,
        })
    }
}

enum Keep {
    Cache(#[allow(dead_code)] Cache),
    Dataset(#[allow(dead_code)] Dataset),
}

/// A RandomX virtual machine bound to one [`Cache`] (light mode) or one [`Dataset`] (fast mode). `Send`, not `Sync`.
pub struct Vm {
    raw: *mut c_void,
    _keep: Keep, // keeps the cache or dataset alive for as long as the VM points at it
    _not_sync: PhantomData<std::cell::Cell<()>>,
}

// SAFETY: a VM owns its scratchpad and only reads the (Sync) cache, so moving it to another
// thread is fine. It is not Sync: `hash` needs `&mut self` and `Cell` in `_not_sync` makes
// the compiler enforce that.
unsafe impl Send for Vm {}

impl Vm {
    /// `flags` is usually the same value the cache was built with.
    pub fn new(cache: &Cache, flags: u32) -> Result<Vm, Error> {
        let flags = (flags & !flag::LARGE_PAGES) & !flag::FULL_MEM;
        // SAFETY: the cache pointer is live (we hold an Arc); no dataset in light mode.
        let vm = unsafe { sys::randomx_create_vm(flags as c_int, cache.raw.0, std::ptr::null_mut()) };
        if vm.is_null() {
            return Err(Error::Vm);
        }
        Ok(Vm {
            raw: vm,
            _keep: Keep::Cache(cache.clone()),
            _not_sync: PhantomData,
        })
    }

    /// A fast-mode VM over a [`Dataset`]: the same hashes as a light-mode VM of the same key, much faster.
    pub fn new_fast(dataset: &Dataset) -> Result<Vm, Error> {
        let flags = (dataset.flags & !flag::LARGE_PAGES) | flag::FULL_MEM;
        // SAFETY: the dataset pointer is live (we hold an Arc) and filled; fast mode takes no cache.
        let vm = unsafe { sys::randomx_create_vm(flags as c_int, std::ptr::null_mut(), dataset.raw.0) };
        if vm.is_null() {
            return Err(Error::Vm);
        }
        Ok(Vm {
            raw: vm,
            _keep: Keep::Dataset(dataset.clone()),
            _not_sync: PhantomData,
        })
    }

    /// Same flags the cache was made with.
    pub fn from_cache(cache: &Cache) -> Result<Vm, Error> {
        Vm::new(cache, cache.flags)
    }

    pub fn hash(&mut self, input: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        // SAFETY: `self.raw` is a live VM (exclusive access via &mut), `input` is a valid slice,
        // `out` has the 32 bytes RandomX writes.
        unsafe { sys::randomx_calculate_hash(self.raw, input.as_ptr().cast(), input.len(), out.as_mut_ptr().cast()) };
        out
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        // SAFETY: non-null, from `randomx_create_vm`, destroyed once. The cache outlives it
        // because `_keep` is dropped after this runs.
        unsafe { sys::randomx_destroy_vm(self.raw) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn dataset_workers_join_started_threads_before_returning_on_spawn_error() {
        let finished = Arc::new(AtomicUsize::new(0));
        let freed = Arc::new(AtomicBool::new(false));
        let saw_freed = Arc::new(AtomicBool::new(false));

        struct BufGuard(Arc<AtomicBool>);
        impl Drop for BufGuard {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let res = {
            let _buf = BufGuard(freed.clone());
            let fin = finished.clone();
            let fr = freed.clone();
            let sf = saw_freed.clone();
            run_dataset_workers(
                4,
                |i, f| {
                    if i == 2 {
                        Err(std::io::Error::other("synthetic spawn failure"))
                    } else {
                        std::thread::Builder::new().spawn(f)
                    }
                },
                move |_| {
                    std::thread::sleep(Duration::from_millis(40));
                    if fr.load(Ordering::SeqCst) {
                        sf.store(true, Ordering::SeqCst);
                    }
                    fin.fetch_add(1, Ordering::SeqCst);
                },
            )
        };
        assert_eq!(res, Err(Error::Dataset));
        assert_eq!(finished.load(Ordering::SeqCst), 2, "all started workers must finish before drop");
        assert!(!saw_freed.load(Ordering::SeqCst), "buffer must not be freed while a worker is running");
    }

    #[test]
    fn dataset_workers_join_remaining_threads_after_worker_panic() {
        let finished = Arc::new(AtomicUsize::new(0));
        let freed = Arc::new(AtomicBool::new(false));
        let saw_freed = Arc::new(AtomicBool::new(false));

        struct BufGuard(Arc<AtomicBool>);
        impl Drop for BufGuard {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let res = {
            let _buf = BufGuard(freed.clone());
            let fin = finished.clone();
            let fr = freed.clone();
            let sf = saw_freed.clone();
            run_dataset_workers(
                3,
                |_, f| std::thread::Builder::new().spawn(f),
                move |i| {
                    if i == 0 {
                        panic!("synthetic worker panic");
                    }
                    std::thread::sleep(Duration::from_millis(40));
                    if fr.load(Ordering::SeqCst) {
                        sf.store(true, Ordering::SeqCst);
                    }
                    fin.fetch_add(1, Ordering::SeqCst);
                },
            )
        };
        assert_eq!(res, Err(Error::Dataset));
        assert_eq!(finished.load(Ordering::SeqCst), 2, "remaining workers must join even after worker 0 panics");
        assert!(!saw_freed.load(Ordering::SeqCst), "buffer must not be freed before remaining workers finish");
    }
}
