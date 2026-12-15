//! What this computer has for RandomX mining: the CPU (name, threads, last-level cache, AES, AVX2) and
//! the memory (total and free). Read once, at run time, so one binary picks the best mining profile on
//! any computer. Nothing here changes a hash; it only helps choose how many threads to run, fast or
//! light mode, and whether to ask for huge pages.
//!
//! Every value is a best guess: when the system does not say, the field is `None` (or false) and the
//! caller keeps its old default.

/// The 2 MiB scratchpad each RandomX thread keeps hot in the CPU's last-level cache.
pub const SCRATCHPAD: u64 = 2 << 20;
/// The 2 GiB dataset of fast mode (2,181,038,016 bytes). The 256 MiB cache it is built from is already
/// held when the memory is checked.
pub const DATASET_BYTES: u64 = 2_181_038_016;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cpu {
    /// The CPU's own name, e.g. "AMD Ryzen 7 5825U with Radeon Graphics".
    pub brand: Option<String>,
    /// Logical processors (threads) the system lets this process use.
    pub threads: usize,
    /// Total last-level (L3) cache in bytes, over all its slices.
    pub l3_bytes: Option<u64>,
    /// Hardware AES (much faster RandomX).
    pub aes: bool,
    /// AVX2 (faster dataset and cache builds).
    pub avx2: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// Physical memory in bytes.
    pub total: Option<u64>,
    /// Memory that can be had now without pushing other programs out to disk.
    pub available: Option<u64>,
}

pub fn cpu() -> Cpu {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut c = Cpu {
        threads,
        ..Cpu::default()
    };
    x86::fill(&mut c);
    if c.l3_bytes.is_none() {
        c.l3_bytes = os::l3_bytes();
    }
    if c.brand.is_none() {
        c.brand = os::brand();
    }
    c
}

pub fn memory() -> Memory {
    os::memory()
}

/// CPU time used so far, in seconds: by every program on the computer (all cores added up), and by this
/// program. Over a short window their difference is what other programs used, which a speed test must
/// not count as this PC's speed. `None` where it cannot be read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CpuTimes {
    pub all_busy: f64,
    pub own: f64,
}

pub fn cpu_times() -> Option<CpuTimes> {
    os::cpu_times()
}

/// The number of mining threads that gives the most hashes: one per 2 MiB of last-level cache (more
/// threads push each other's scratchpads out of the cache and every thread slows down), and never more
/// than `cap`. `None` when the cache size is unknown.
pub fn best_threads(cpu: &Cpu, cap: usize) -> Option<usize> {
    let l3 = cpu.l3_bytes?;
    let by_cache = (l3 / SCRATCHPAD).max(1) as usize;
    Some(by_cache.min(cap.max(1)))
}

/// Whether fast mode (the 2 GiB dataset) fits in memory without paging. In fast mode every hash reads
/// the dataset at random, so a dataset partly on disk mines far slower than light mode. Unknown: yes.
pub fn fast_mode_fits(mem: &Memory) -> bool {
    match mem.available {
        Some(a) => a >= DATASET_BYTES + (512 << 20),
        None => true,
    }
}

/// Whether to ask for huge pages. Huge pages are memory the system can never page out, so on a computer
/// with little memory 2 GiB of them squeeze every other program. Unknown: yes.
pub fn huge_pages_suit(mem: &Memory) -> bool {
    match mem.total {
        Some(t) => t >= 6 << 30,
        None => true,
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::Cpu;
    use std::arch::x86_64::{__cpuid, __cpuid_count, CpuidResult};

    #[allow(unused_unsafe)]
    fn id(leaf: u32, sub: u32) -> CpuidResult {
        // SAFETY: CPUID exists on every x86-64 CPU; leaves above the maximum return zeros or the
        // highest basic leaf, which the callers check against the maximum first.
        unsafe { __cpuid_count(leaf, sub) }
    }

    #[allow(unused_unsafe)]
    fn max(leaf: u32) -> u32 {
        // SAFETY: as above; leaf 0 and 0x8000_0000 give the highest leaf of each range.
        unsafe { __cpuid(leaf) }.eax
    }

    pub fn fill(c: &mut Cpu) {
        let basic = max(0);
        let ext = max(0x8000_0000);
        if basic >= 1 {
            c.aes = id(1, 0).ecx & (1 << 25) != 0;
        }
        if basic >= 7 {
            c.avx2 = id(7, 0).ebx & (1 << 5) != 0;
        }
        if ext >= 0x8000_0004 {
            let mut b = Vec::with_capacity(48);
            for leaf in 0x8000_0002..=0x8000_0004 {
                let r = id(leaf, 0);
                for v in [r.eax, r.ebx, r.ecx, r.edx] {
                    b.extend_from_slice(&v.to_le_bytes());
                }
            }
            let s = String::from_utf8_lossy(&b)
                .trim_matches(char::from(0))
                .trim()
                .to_string();
            if !s.is_empty() {
                c.brand = Some(s);
            }
        }
        // the deterministic cache leaves: Intel 4, AMD 0x8000_001D (same layout)
        let vendor_amd = {
            let r = id(0, 0);
            r.ebx == u32::from_le_bytes(*b"Auth") || r.ebx == u32::from_le_bytes(*b"Hygo")
        };
        let leaf = if vendor_amd && ext >= 0x8000_001D {
            0x8000_001D
        } else if basic >= 4 {
            4
        } else {
            return;
        };
        for sub in 0..16 {
            let r = id(leaf, sub);
            let kind = r.eax & 0x1f;
            if kind == 0 {
                break;
            }
            if (r.eax >> 5) & 0x7 != 3 || kind == 1 {
                continue; // not level 3, or a data-only cache
            }
            let ways = ((r.ebx >> 22) & 0x3ff) as u64 + 1;
            let parts = ((r.ebx >> 12) & 0x3ff) as u64 + 1;
            let line = (r.ebx & 0xfff) as u64 + 1;
            let sets = r.ecx as u64 + 1;
            let size = ways * parts * line * sets;
            // logical processors on one slice (at most)
            let sharing = ((r.eax >> 14) & 0xfff) as u64 + 1;
            // AMD CPUs with several core complexes have one L3 slice per complex: count the slices
            let slices = (c.threads as u64).div_ceil(sharing).max(1);
            c.l3_bytes = Some(size * if vendor_amd { slices } else { 1 });
            return;
        }
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod x86 {
    pub fn fill(_c: &mut super::Cpu) {}
}

#[cfg(target_os = "linux")]
mod os {
    use super::Memory;

    pub fn memory() -> Memory {
        let m = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let kib = |name: &str| {
            m.lines()
                .find_map(|l| l.strip_prefix(name))
                .and_then(|r| r.split_whitespace().next())
                .and_then(|v| v.parse::<u64>().ok())
                .map(|v| v * 1024)
        };
        // free reserved huge pages (vm.nr_hugepages) are not in MemAvailable, but the dataset can use them
        let huge_free = match (kib("HugePages_Free:"), kib("Hugepagesize:")) {
            (Some(n), Some(size)) => n / 1024 * size, // HugePages_Free is a count, not kB
            _ => 0,
        };
        Memory {
            total: kib("MemTotal:"),
            available: kib("MemAvailable:").map(|a| a + huge_free),
        }
    }

    pub fn l3_bytes() -> Option<u64> {
        // used where CPUID has no cache leaves (Arm): sum the distinct L3 slices
        let mut seen = std::collections::BTreeMap::new();
        for e in std::fs::read_dir("/sys/devices/system/cpu").ok()?.flatten() {
            let dir = e.path().join("cache");
            for idx in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let p = idx.path();
                let read = |f: &str| std::fs::read_to_string(p.join(f)).map(|s| s.trim().to_string()).ok();
                if read("level").as_deref() != Some("3") {
                    continue;
                }
                let (Some(size), Some(shared)) = (read("size"), read("shared_cpu_list")) else {
                    continue;
                };
                let bytes = size
                    .strip_suffix('K')
                    .and_then(|k| k.parse::<u64>().ok())
                    .map(|k| k * 1024)
                    .or_else(|| {
                        size.strip_suffix('M')
                            .and_then(|m| m.parse::<u64>().ok())
                            .map(|m| m << 20)
                    });
                if let Some(b) = bytes {
                    seen.insert(shared, b);
                }
            }
        }
        (!seen.is_empty()).then(|| seen.values().sum())
    }

    /// /proc/stat and /proc/self/stat count in clock ticks, 100 a second on Linux (USER_HZ).
    pub fn cpu_times() -> Option<super::CpuTimes> {
        const HZ: f64 = 100.0;
        let stat = std::fs::read_to_string("/proc/stat").ok()?;
        let all: Vec<u64> = stat
            .lines()
            .next()?
            .strip_prefix("cpu ")?
            .split_whitespace()
            .filter_map(|v| v.parse().ok())
            .collect();
        // user nice system idle iowait irq softirq steal: busy is all but idle and iowait
        if all.len() < 5 {
            return None;
        }
        let busy: u64 = all.iter().take(8).sum::<u64>() - all[3] - all[4];
        let me = std::fs::read_to_string("/proc/self/stat").ok()?;
        // after the ")" that ends the program's name: state is field 3, utime 14, stime 15
        let f: Vec<&str> = me.rsplit_once(')')?.1.split_whitespace().collect();
        let own = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
        Some(super::CpuTimes {
            all_busy: busy as f64 / HZ,
            own: own as f64 / HZ,
        })
    }

    pub fn brand() -> Option<String> {
        let c = std::fs::read_to_string("/proc/cpuinfo").ok()?;
        c.lines()
            .find(|l| l.starts_with("model name") || l.starts_with("Model"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_string())
    }
}

#[cfg(windows)]
mod os {
    use super::Memory;

    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
        fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn GetProcessTimes(
            process: *mut std::ffi::c_void,
            creation: *mut u64,
            exit: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
    }

    /// FILETIMEs count 100 ns. The system's kernel time includes its idle time.
    pub fn cpu_times() -> Option<super::CpuTimes> {
        let (mut idle, mut kernel, mut user) = (0u64, 0u64, 0u64);
        let (mut c, mut e, mut pk, mut pu) = (0u64, 0u64, 0u64, 0u64);
        // SAFETY: each pointer is to a u64, the size and layout of a FILETIME; the pseudo-handle of the current
        // process needs no closing.
        let ok = unsafe {
            GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0
                && GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut pk, &mut pu) != 0
        };
        ok.then(|| super::CpuTimes {
            all_busy: (kernel + user).saturating_sub(idle) as f64 / 1e7,
            own: (pk + pu) as f64 / 1e7,
        })
    }

    pub fn memory() -> Memory {
        let mut s = MemoryStatusEx {
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            memory_load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        };
        // SAFETY: `s` is a properly sized MEMORYSTATUSEX with `length` set, as the call requires.
        if unsafe { GlobalMemoryStatusEx(&mut s) } == 0 {
            return Memory::default();
        }
        // free physical memory (standby cache counts as free: Windows gives it up at once)
        Memory {
            total: Some(s.total_phys),
            available: Some(s.avail_phys),
        }
    }

    pub fn l3_bytes() -> Option<u64> {
        None
    }

    pub fn brand() -> Option<String> {
        None
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::Memory;
    use std::ffi::{c_char, c_int, c_void};

    extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            old: *mut c_void,
            oldlen: *mut usize,
            new: *mut c_void,
            newlen: usize,
        ) -> c_int;
    }

    fn u64_of(name: &[u8]) -> Option<u64> {
        let mut v: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        // SAFETY: `name` is NUL-terminated; `v` has room for `len` bytes and the call writes at most that.
        let r = unsafe {
            sysctlbyname(
                name.as_ptr().cast(),
                (&mut v as *mut u64).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (r == 0).then_some(v)
    }

    pub fn memory() -> Memory {
        Memory {
            total: u64_of(b"hw.memsize\0"),
            available: None, // macOS keeps memory full of cache; it gives way to the miner
        }
    }

    pub fn l3_bytes() -> Option<u64> {
        u64_of(b"hw.l3cachesize\0").filter(|v| *v > 0)
    }

    pub fn cpu_times() -> Option<super::CpuTimes> {
        None // not read on macOS yet: the speed test there checks only that its rates hold steady
    }

    pub fn brand() -> Option<String> {
        None
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
mod os {
    pub fn memory() -> super::Memory {
        super::Memory::default()
    }
    pub fn l3_bytes() -> Option<u64> {
        None
    }
    pub fn brand() -> Option<String> {
        None
    }
    pub fn cpu_times() -> Option<super::CpuTimes> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn cpu_times_count_this_programs_own_work() {
        let a = cpu_times().expect("CPU times on this system");
        let t = std::time::Instant::now();
        let mut x = 0u64;
        while t.elapsed() < std::time::Duration::from_millis(300) {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        }
        std::hint::black_box(x);
        let b = cpu_times().unwrap();
        let own = b.own - a.own;
        assert!(own > 0.15 && own < 1.0, "this thread worked about 0.3 s, counted {own}");
        assert!(b.all_busy - a.all_busy >= own * 0.8, "every program's time includes this one's: {a:?} {b:?}");
    }

    fn cpu_with(l3_mib: u64, threads: usize) -> Cpu {
        Cpu {
            threads,
            l3_bytes: Some(l3_mib << 20),
            ..Cpu::default()
        }
    }

    #[test]
    fn one_thread_per_two_mib_of_cache() {
        assert_eq!(
            best_threads(&cpu_with(16, 16), 15),
            Some(8),
            "Ryzen 7 5825U: 16 MiB, 16 threads"
        );
        assert_eq!(best_threads(&cpu_with(30, 24), 23), Some(15), "i7-13700K");
        assert_eq!(best_threads(&cpu_with(3, 4), 3), Some(1), "an old dual-core i3");
        assert_eq!(best_threads(&cpu_with(6, 4), 3), Some(3), "never past the cap");
        assert_eq!(best_threads(&cpu_with(1, 2), 1), Some(1), "at least one");
        assert_eq!(best_threads(&Cpu::default(), 7), None, "unknown cache: no advice");
    }

    #[test]
    fn fast_mode_and_huge_pages_need_memory() {
        let gib = |g: u64| g << 30;
        assert!(fast_mode_fits(&Memory {
            total: Some(gib(16)),
            available: Some(gib(8))
        }));
        assert!(!fast_mode_fits(&Memory {
            total: Some(gib(4)),
            available: Some(gib(2))
        }));
        assert!(fast_mode_fits(&Memory::default()), "unknown: try it");
        assert!(huge_pages_suit(&Memory {
            total: Some(gib(8)),
            available: None
        }));
        assert!(!huge_pages_suit(&Memory {
            total: Some(gib(4)),
            available: None
        }));
    }

    #[test]
    fn this_computer_reads() {
        let (c, m) = (cpu(), memory());
        eprintln!("{c:?} {m:?} best {:?}", best_threads(&c, c.threads));
        assert!(c.threads >= 1);
    }
}
