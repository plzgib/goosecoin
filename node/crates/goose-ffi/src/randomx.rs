//! RandomX v1.2.1, light mode (256 MiB cache) as `chain/randomx.py` uses it for block verification, and
//! fast mode (a 2 GiB [`Dataset`]) for mining. Both give the same hashes.
//!
//! Huge pages ("large pages" on Windows) are for mining only: a [`Dataset`] asked for with
//! [`flag::LARGE_PAGES`] tries them first and falls back to normal memory; [`Dataset::pages`] says which
//! it got. They change only how the memory is held, never a hash. Block checks never use them.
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
        pub fn randomx_calculate_hash_first(vm: *mut c_void, input: *const c_void, len: usize);
        pub fn randomx_calculate_hash_next(vm: *mut c_void, next: *const c_void, len: usize, out: *mut c_void);
        pub fn randomx_alloc_dataset(flags: c_int) -> *mut c_void;
        pub fn randomx_dataset_item_count() -> std::os::raw::c_ulong;
        pub fn randomx_init_dataset(
            dataset: *mut c_void,
            cache: *mut c_void,
            start_item: std::os::raw::c_ulong,
            item_count: std::os::raw::c_ulong,
        );
        pub fn randomx_release_dataset(dataset: *mut c_void);
        pub fn randomx_get_dataset_memory(dataset: *mut c_void) -> *mut c_void;
    }
}

/// The size of one dataset item (`RANDOMX_DATASET_ITEM_SIZE`).
const DATASET_ITEM_SIZE: u64 = 64;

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

/// How the memory of a [`Dataset`] is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pages {
    /// Huge pages, asked for and given (Windows: the account holds "Lock pages in memory"; Linux:
    /// enough `vm.nr_hugepages`; macOS on Intel: superpages).
    Large,
    /// Linux: normal memory, with transparent huge pages asked of the kernel (`madvise`). The kernel
    /// gives them when its setting is `madvise` or `always` and it has free 2 MiB blocks.
    Transparent,
    /// Normal pages.
    Normal,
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
    flags: u32,   // without LARGE_PAGES and FULL_MEM
    pages: Pages, // Large: VMs try huge pages for their scratchpads too
}

/// Tells whether the memory of a [`Dataset`] is still held (by a clone or a VM) without holding it.
pub struct DatasetWatch(std::sync::Weak<RawDataset>);

impl DatasetWatch {
    pub fn in_use(&self) -> bool {
        self.0.strong_count() > 0
    }
}

/// Asks the kernel for transparent huge pages on the 2 MiB blocks inside `len` bytes at `p`, before
/// they are first written. Advice only: nothing changes when the kernel says no.
#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
fn ask_transparent_huge_pages(p: *mut c_void, len: usize) -> bool {
    extern "C" {
        fn madvise(addr: *mut c_void, len: usize, advice: c_int) -> c_int;
    }
    const MADV_HUGEPAGE: c_int = 14;
    const HUGE: usize = 2 << 20;
    let start = (p as usize).next_multiple_of(HUGE);
    let end = (p as usize + len) / HUGE * HUGE;
    if end <= start {
        return false;
    }
    // SAFETY: [start, end) lies inside the live allocation of `len` bytes at `p`, and both ends are
    // page aligned; MADV_HUGEPAGE only changes how the kernel backs the pages, never their contents.
    unsafe { madvise(start as *mut c_void, end - start, MADV_HUGEPAGE) == 0 }
}

#[cfg(not(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
fn ask_transparent_huge_pages(_p: *mut c_void, _len: usize) -> bool {
    false
}

/// Huge pages the dataset and a few scratchpads need (the dataset alone is 2,181,038,016 bytes: 1,040).
const HUGE_PAGES_NEEDED: u64 = 1_100;

/// Whether the cgroup limits for 2 MiB huge pages leave `pages` of them free, in this cgroup and in
/// every parent up to the mount. `cgroup` is the text of `/proc/self/cgroup`; `read` gives the text
/// of a file, or `None` when there is none. A limit that is not there is no limit.
#[cfg(any(target_os = "linux", test))]
fn cgroup_huge_pages_fit(pages: u64, cgroup: &str, read: &dyn Fn(&str) -> Option<String>) -> bool {
    let need = pages * (2 << 20);
    // (mount, limit file, usage file) for each hierarchy: v2 lines read `0::/path`, v1 `n:hugetlb:/path`
    cgroup.lines().all(|line| {
        let mut f = line.splitn(3, ':');
        let (_, ctrl, path) = (f.next(), f.next().unwrap_or(""), f.next().unwrap_or(""));
        let (mount, max, cur) = if ctrl.is_empty() && line.starts_with("0::") {
            ("/sys/fs/cgroup", "hugetlb.2MB.max", "hugetlb.2MB.current")
        } else if ctrl.split(',').any(|c| c == "hugetlb") {
            (
                "/sys/fs/cgroup/hugetlb",
                "hugetlb.2MB.limit_in_bytes",
                "hugetlb.2MB.usage_in_bytes",
            )
        } else {
            return true;
        };
        let parts: Vec<&str> = path
            .trim_end()
            .split('/')
            .filter(|p| !p.is_empty() && *p != "..")
            .collect();
        (0..=parts.len()).all(|n| {
            let dir = format!(
                "{mount}{}",
                parts[..n].iter().map(|p| format!("/{p}")).collect::<String>()
            );
            let num = |name: &str| read(&format!("{dir}/{name}"))?.trim().parse::<u64>().ok();
            // "max" (v2 without a limit) does not parse: no limit
            num(max).is_none_or(|cap| cap.saturating_sub(num(cur).unwrap_or(0)) >= need)
        })
    })
}

/// Linux: whether RandomX's explicit huge pages (`MAP_HUGETLB | MAP_POPULATE`) are safe to ask for. Not
/// when the default huge page is not 2 MiB (RandomX would free with the wrong length and leak), and not
/// when a cgroup limit (v2 or v1, this cgroup or a parent) leaves fewer than `pages` huge pages free
/// (the first write past the cap would kill the process with SIGBUS instead of failing the
/// allocation). Other systems: always.
#[cfg(target_os = "linux")]
fn explicit_huge_pages_fit(pages: u64) -> bool {
    let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    if !meminfo
        .lines()
        .any(|l| l.split_whitespace().eq(["Hugepagesize:", "2048", "kB"]))
    {
        return false;
    }
    let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    cgroup_huge_pages_fit(pages, &cgroup, &|f| std::fs::read_to_string(f).ok())
}

#[cfg(not(target_os = "linux"))]
fn explicit_huge_pages_fit(_pages: u64) -> bool {
    true
}

/// Runs `alloc`, which asks RandomX for huge pages, when `pages` of them fit; null when they do not.
/// One at a time: `MAP_POPULATE` counts the pages as used before `alloc` returns, so the next check
/// sees them and threads that start together cannot pass a limit together.
fn alloc_huge(pages: u64, alloc: impl FnOnce() -> *mut c_void) -> *mut c_void {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if explicit_huge_pages_fit(pages) {
        alloc()
    } else {
        std::ptr::null_mut()
    }
}

/// Runs `work(start, count)` on `threads` threads, one slice of `0..items` each (the slices do not
/// overlap and cover every item; the last one takes the remainder). Every thread that started is
/// joined before this returns, on every path: when a thread cannot be started (no memory, a thread
/// limit) the rest are not started, and a thread that panics does not stop the others from being
/// joined. Either is `Err(Error::Dataset)`, so the caller falls back to light mode. Idea and first
/// fix by SidGrip (community PR 74).
fn in_slices(items: u64, threads: u64, work: &(dyn Fn(u64, u64) + Sync)) -> Result<(), Error> {
    in_slices_or_fail_at(items, threads, None, work)
}

/// [`in_slices`], where tests can make thread `fail_at` fail to start.
fn in_slices_or_fail_at(
    items: u64,
    threads: u64,
    fail_at: Option<u64>,
    work: &(dyn Fn(u64, u64) + Sync),
) -> Result<(), Error> {
    let threads = threads.clamp(1, items.max(1));
    let per = items / threads;
    std::thread::scope(|s| {
        let mut started = Vec::new();
        let mut ok = true;
        for i in 0..threads {
            let start = i * per;
            let count = if i + 1 == threads { items - start } else { per };
            let spawned = if fail_at == Some(i) {
                Err(std::io::Error::other("thread not started (test)"))
            } else {
                std::thread::Builder::new()
                    .name(format!("rx-dataset-{i}"))
                    .spawn_scoped(s, move || work(start, count))
            };
            match spawned {
                Ok(h) => started.push(h),
                Err(_) => {
                    ok = false;
                    break;
                }
            }
        }
        // joined here one by one, so a panic is seen as `Err` and never re-raised by `scope`
        for h in started {
            ok &= h.join().is_ok();
        }
        if ok {
            Ok(())
        } else {
            Err(Error::Dataset)
        }
    })
}

impl Dataset {
    /// Build the dataset for the key of `cache`, using `threads` threads (a few seconds with all of
    /// a PC's cores). `Err(Error::Dataset)` when the memory is not there: the caller falls back to
    /// light mode. `flags` as for [`Cache::new`], plus [`flag::LARGE_PAGES`] to try huge pages first
    /// (normal memory when they cannot be had; see [`Dataset::pages`]).
    pub fn new(cache: &Cache, flags: u32, threads: usize) -> Result<Dataset, Error> {
        let large = flags & flag::LARGE_PAGES != 0;
        let flags = (flags & !flag::LARGE_PAGES) & !flag::FULL_MEM;
        // SAFETY: takes no arguments.
        let items = unsafe { sys::randomx_dataset_item_count() } as u64;
        let mut pages = Pages::Large;
        let mut p = if large {
            // SAFETY: plain allocation; null (huge pages refused or not enough of them) is checked below.
            alloc_huge(HUGE_PAGES_NEEDED, || unsafe {
                sys::randomx_alloc_dataset((flags | flag::FULL_MEM | flag::LARGE_PAGES) as c_int)
            })
        } else {
            std::ptr::null_mut()
        };
        if p.is_null() {
            // SAFETY: plain allocation; null is checked below.
            p = unsafe { sys::randomx_alloc_dataset((flags | flag::FULL_MEM) as c_int) };
            if p.is_null() {
                return Err(Error::Dataset);
            }
            pages = Pages::Normal;
            if large {
                // SAFETY: `p` is a live dataset; its memory is `items` items long and not yet written.
                let mem = unsafe { sys::randomx_get_dataset_memory(p) };
                if ask_transparent_huge_pages(mem, (items * DATASET_ITEM_SIZE) as usize) {
                    pages = Pages::Transparent;
                }
            }
        }
        let raw = RawDataset(p); // from here on Drop releases it
        let threads = threads as u64;
        let cache_ptr = cache.raw.0 as usize;
        let data_ptr = p as usize;
        // On every way out of `in_slices` (a thread that cannot start, one that panics) all started
        // threads are joined first, so `raw` is never released while a thread still writes into it.
        in_slices(items, threads, &|start, count| {
            // SAFETY: the cache is live and read-only for the whole build (the caller's `cache` is
            // borrowed until `in_slices` has joined every thread); the dataset is live (`raw` is
            // dropped only after `in_slices` returns); the item ranges of the threads do not
            // overlap, which RandomX allows.
            unsafe {
                sys::randomx_init_dataset(
                    data_ptr as *mut c_void,
                    cache_ptr as *mut c_void,
                    start as std::os::raw::c_ulong,
                    count as std::os::raw::c_ulong,
                )
            }
        })?;
        Ok(Dataset {
            raw: Arc::new(raw),
            flags,
            pages,
        })
    }

    /// How the dataset's memory is held.
    pub fn pages(&self) -> Pages {
        self.pages
    }

    /// How many clones and VMs hold this dataset's memory (this one included).
    pub fn holders(&self) -> usize {
        Arc::strong_count(&self.raw)
    }

    /// A [`DatasetWatch`] on this dataset's memory.
    pub fn watch(&self) -> DatasetWatch {
        DatasetWatch(Arc::downgrade(&self.raw))
    }
}

enum Keep {
    Cache(#[allow(dead_code)] Cache),
    Dataset(#[allow(dead_code)] Dataset),
}

/// A RandomX virtual machine bound to one [`Cache`] (light mode) or one [`Dataset`] (fast mode). `Send`, not `Sync`.
pub struct Vm {
    raw: *mut c_void,
    primed: bool, // a hash was begun with `hash_first` and `hash_next` may finish it
    _keep: Keep,  // keeps the cache or dataset alive for as long as the VM points at it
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
            primed: false,
            _keep: Keep::Cache(cache.clone()),
            _not_sync: PhantomData,
        })
    }

    /// A fast-mode VM over a [`Dataset`]: the same hashes as a light-mode VM of the same key, much faster.
    /// When the dataset was asked for with huge pages, its 2 MiB scratchpad tries them too (normal
    /// memory when they cannot be had).
    pub fn new_fast(dataset: &Dataset) -> Result<Vm, Error> {
        let flags = dataset.flags | flag::FULL_MEM;
        let create = |flags: u32| {
            // SAFETY: the dataset pointer is live (we hold an Arc) and filled; fast mode takes no cache.
            unsafe { sys::randomx_create_vm(flags as c_int, std::ptr::null_mut(), dataset.raw.0) }
        };
        // only when the dataset got them: a refused large-page VM makes RandomX free a null scratchpad
        let mut vm = if dataset.pages == Pages::Large {
            alloc_huge(1, || create(flags | flag::LARGE_PAGES)) // the scratchpad is one huge page
        } else {
            std::ptr::null_mut()
        };
        if vm.is_null() {
            vm = create(flags);
        }
        if vm.is_null() {
            return Err(Error::Vm);
        }
        Ok(Vm {
            raw: vm,
            primed: false,
            _keep: Keep::Dataset(dataset.clone()),
            _not_sync: PhantomData,
        })
    }

    /// A fast-mode VM (over a [`Dataset`]), not a light-mode one.
    pub fn is_fast(&self) -> bool {
        matches!(self._keep, Keep::Dataset(_))
    }

    /// Same flags the cache was made with.
    pub fn from_cache(cache: &Cache) -> Result<Vm, Error> {
        Vm::new(cache, cache.flags)
    }

    pub fn hash(&mut self, input: &[u8]) -> [u8; 32] {
        self.primed = false; // the scratchpad is overwritten: a begun hash is gone
        let mut out = [0u8; 32];
        // SAFETY: `self.raw` is a live VM (exclusive access via &mut), `input` is a valid slice,
        // `out` has the 32 bytes RandomX writes.
        unsafe { sys::randomx_calculate_hash(self.raw, input.as_ptr().cast(), input.len(), out.as_mut_ptr().cast()) };
        out
    }
}

impl Vm {
    /// Begin hashing `input` for [`Vm::hash_next`], which finishes it while it begins the next input.
    /// Mining a run of nonces this way overlaps the end of one hash with the start of the next (the
    /// same hashes as [`Vm::hash`], a few percent faster). Beginning again throws a begun hash away.
    pub fn hash_first(&mut self, input: &[u8]) {
        // SAFETY: `self.raw` is a live VM (exclusive access via &mut), `input` is a valid slice.
        unsafe { sys::randomx_calculate_hash_first(self.raw, input.as_ptr().cast(), input.len()) };
        self.primed = true;
    }

    /// The hash of the input begun last (by [`Vm::hash_first`] or the previous `hash_next`), and begin
    /// `next`. Panics when no hash was begun.
    pub fn hash_next(&mut self, next: &[u8]) -> [u8; 32] {
        assert!(self.primed, "hash_next needs a hash begun with hash_first");
        let mut out = [0u8; 32];
        // SAFETY: `self.raw` is a live VM whose scratchpad holds a begun hash (`primed`), `next` is a
        // valid slice, `out` has the 32 bytes RandomX writes.
        unsafe {
            sys::randomx_calculate_hash_next(self.raw, next.as_ptr().cast(), next.len(), out.as_mut_ptr().cast())
        };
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    fn slices(items: u64, threads: u64) -> Vec<(u64, u64)> {
        let got = Mutex::new(Vec::new());
        in_slices(items, threads, &|start, count| got.lock().unwrap().push((start, count))).unwrap();
        let mut got = got.into_inner().unwrap();
        got.sort();
        got
    }

    #[test]
    fn the_slices_cover_every_item_once() {
        assert_eq!(slices(10, 3), vec![(0, 3), (3, 3), (6, 4)]);
        assert_eq!(slices(10, 1), vec![(0, 10)]);
        assert_eq!(slices(10, 0), vec![(0, 10)], "no threads asked: one");
        assert_eq!(
            slices(3, 8),
            vec![(0, 1), (1, 1), (2, 1)],
            "never more threads than items"
        );
        for (items, threads) in [(34_078_719u64, 32u64), (1_000, 7), (5, 5)] {
            let mut next = 0;
            for (start, count) in slices(items, threads) {
                assert_eq!(start, next, "no gap and no overlap");
                next += count;
            }
            assert_eq!(next, items);
        }
    }

    /// `work` for the tests below: waits a little, so a thread still runs when a build that does not
    /// wait for it would already have returned, then counts itself done.
    fn slow(done: &AtomicUsize) -> impl Fn(u64, u64) + Sync + '_ {
        move |_, _| {
            std::thread::sleep(Duration::from_millis(60));
            done.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_thread_that_cannot_start_waits_for_the_started_ones() {
        let done = AtomicUsize::new(0);
        let r = in_slices_or_fail_at(100, 4, Some(2), &slow(&done));
        assert_eq!(r, Err(Error::Dataset));
        assert_eq!(
            done.load(Ordering::SeqCst),
            2,
            "threads 0 and 1 finished before the return; 2 and 3 never ran"
        );
        let done = AtomicUsize::new(0);
        assert_eq!(in_slices_or_fail_at(100, 4, Some(0), &slow(&done)), Err(Error::Dataset));
        assert_eq!(done.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_thread_that_panics_waits_for_the_others() {
        let done = AtomicUsize::new(0);
        let work = |start: u64, count: u64| {
            if start == 0 {
                panic!("a dataset thread fails (test)");
            }
            slow(&done)(start, count)
        };
        assert_eq!(in_slices(100, 4, &work), Err(Error::Dataset));
        assert_eq!(
            done.load(Ordering::SeqCst),
            3,
            "the other three finished before the return"
        );
    }

    #[test]
    fn all_threads_finish_before_a_good_build_returns() {
        let done = AtomicUsize::new(0);
        assert_eq!(in_slices(100, 4, &slow(&done)), Ok(()));
        assert_eq!(done.load(Ordering::SeqCst), 4);
    }

    /// Fake cgroup files: (path, number or text) pairs; numbers are counted in 2 MiB pages.
    fn files(list: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: std::collections::HashMap<String, String> = list
            .iter()
            .map(|(k, v)| {
                let v = v
                    .parse::<u64>()
                    .map_or(v.to_string(), |pages| (pages * (2 << 20)).to_string());
                (k.to_string(), v)
            })
            .collect();
        move |p| map.get(p).cloned()
    }

    #[test]
    fn a_capped_parent_cgroup_is_refused() {
        let read = files(&[
            ("/sys/fs/cgroup/pod/hugetlb.2MB.max", "100"),
            ("/sys/fs/cgroup/pod/ctr/hugetlb.2MB.max", "max"),
        ]);
        assert!(!cgroup_huge_pages_fit(HUGE_PAGES_NEEDED, "0::/pod/ctr\n", &read));
    }

    #[test]
    fn a_cap_that_is_partly_used_is_refused() {
        // 1,200 pages capped, 200 in use: 1,000 free is not enough
        let read = files(&[
            ("/sys/fs/cgroup/a/hugetlb.2MB.max", "1200"),
            ("/sys/fs/cgroup/a/hugetlb.2MB.current", "200"),
        ]);
        assert!(!cgroup_huge_pages_fit(HUGE_PAGES_NEEDED, "0::/a\n", &read));
    }

    #[test]
    fn a_cgroup_v1_cap_is_refused() {
        let read = files(&[("/sys/fs/cgroup/hugetlb/x/hugetlb.2MB.limit_in_bytes", "2")]);
        assert!(!cgroup_huge_pages_fit(
            HUGE_PAGES_NEEDED,
            "4:hugetlb:/x\n3:cpu,cpuacct:/x\n",
            &read
        ));
    }

    #[test]
    fn the_mounts_own_cap_counts_in_a_container_root() {
        // a container often reads `0::/` and the cap is in the mount's own files
        let read = files(&[("/sys/fs/cgroup/hugetlb.2MB.max", "100")]);
        assert!(!cgroup_huge_pages_fit(HUGE_PAGES_NEEDED, "0::/\n", &read));
    }

    #[test]
    fn a_cgroup_v1_cap_that_is_partly_used_is_refused() {
        let read = files(&[
            ("/sys/fs/cgroup/hugetlb/x/hugetlb.2MB.limit_in_bytes", "1200"),
            ("/sys/fs/cgroup/hugetlb/x/hugetlb.2MB.usage_in_bytes", "200"),
        ]);
        assert!(!cgroup_huge_pages_fit(HUGE_PAGES_NEEDED, "4:hugetlb:/x\n", &read));
    }

    #[test]
    fn exactly_the_needed_free_pages_is_accepted() {
        let read = files(&[
            ("/sys/fs/cgroup/a/hugetlb.2MB.max", "1300"),
            ("/sys/fs/cgroup/a/hugetlb.2MB.current", "200"),
        ]);
        assert!(cgroup_huge_pages_fit(HUGE_PAGES_NEEDED, "0::/a\n", &read));
        let read = files(&[("/sys/fs/cgroup/hugetlb/hugetlb.2MB.limit_in_bytes", "1100")]);
        assert!(cgroup_huge_pages_fit(HUGE_PAGES_NEEDED, "5:hugetlb:/\n", &read));
    }

    #[test]
    fn a_scratchpad_needs_one_free_page() {
        let used = |pages: &str| {
            files(&[
                ("/sys/fs/cgroup/a/hugetlb.2MB.max", "1100"),
                ("/sys/fs/cgroup/a/hugetlb.2MB.current", pages),
            ])
        };
        assert!(cgroup_huge_pages_fit(1, "0::/a\n", &used("1099")));
        assert!(!cgroup_huge_pages_fit(1, "0::/a\n", &used("1100")));
    }

    #[test]
    fn no_limit_files_means_no_limit() {
        let none = files(&[]);
        assert!(cgroup_huge_pages_fit(HUGE_PAGES_NEEDED, "0::/a/b\n", &none));
        assert!(cgroup_huge_pages_fit(HUGE_PAGES_NEEDED, "", &none));
        assert!(cgroup_huge_pages_fit(HUGE_PAGES_NEEDED, "4:cpu:/a\n", &none));
        let max = files(&[("/sys/fs/cgroup/a/hugetlb.2MB.max", "max")]);
        assert!(cgroup_huge_pages_fit(HUGE_PAGES_NEEDED, "0::/a\n", &max));
    }
}
