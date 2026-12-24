//! A stop signal, Ctrl+C, a log-off or a shutdown ends the wallet the way Quit does: science is stopped and
//! the settings are saved first (the window's own Quit and a crash of the main thread already do).
//!
//! On Windows the console events below reach only a wallet started from a console. The window program gets
//! log-off, sign-out, shutdown and restart as WM_ENDSESSION instead, which `shell.rs` handles (LoopDestroyed).
//!
//! The handlers only set a flag, which is all a signal handler may safely do; the watcher in `shell.rs`
//! sees the flag, closes the backend and ends the program. A kill (-9) and a power cut cannot be covered by any
//! program. No dependency: the system calls are declared here, as `power.rs` does for the battery.

use std::sync::atomic::{AtomicBool, Ordering};

/// Set by a stop signal or a console end event.
pub static STOP: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
mod sys {
    use super::{Ordering, STOP};

    extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
        pub fn _exit(code: i32) -> !;
    }

    extern "C" fn on_signal(_: i32) {
        STOP.store(true, Ordering::SeqCst);
    }

    pub fn install() {
        // hang-up, interrupt, terminate
        for sig in [1, 2, 15] {
            // SAFETY: the handler only stores into an atomic
            unsafe {
                signal(sig, on_signal as extern "C" fn(i32) as usize);
            }
        }
    }
}

#[cfg(windows)]
mod sys {
    use super::{Ordering, STOP};
    use std::time::{Duration, Instant};

    extern "system" {
        fn SetConsoleCtrlHandler(h: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }

    /// Ctrl+C, Ctrl+Break, console close, log-off, shutdown: Windows ends the program when this returns
    /// (a few seconds at most), so it waits here while the watcher stops science and ends the program.
    extern "system" fn on_event(_: u32) -> i32 {
        STOP.store(true, Ordering::SeqCst);
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(50));
        }
        1
    }

    pub fn install() {
        // SAFETY: registers a function that stores into an atomic and sleeps
        unsafe {
            SetConsoleCtrlHandler(Some(on_event), 1);
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod sys {
    pub fn install() {}
}

/// Call once at start.
pub fn install() {
    sys::install();
}

/// Has an end been asked for?
pub fn asked() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// Ends the program from a thread that is not the window's, once the backend is closed. On Unix with `_exit`, which
/// skips the exit handlers: those of the web view take apart what the window's thread still uses, and it can crash (#233).
pub fn end_now(code: i32) -> ! {
    #[cfg(unix)]
    // SAFETY: ends the process and touches none of its memory
    unsafe {
        sys::_exit(code);
    }
    #[cfg(not(unix))]
    std::process::exit(code);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    extern "C" {
        fn raise(sig: i32) -> i32;
    }

    #[test]
    fn a_stop_signal_sets_the_flag_and_does_not_end_the_program() {
        install();
        assert!(!asked());
        // SAFETY: a signal this process has just taken over
        assert_eq!(unsafe { raise(15) }, 0);
        assert!(asked());
    }

    /// Run again (`--exact`, with the variable below set) this test program ends itself, with an exit handler that aborts.
    #[test]
    fn the_end_runs_no_exit_handler() {
        extern "C" {
            fn atexit(f: extern "C" fn()) -> i32;
        }
        extern "C" fn crash() {
            std::process::abort();
        }
        if std::env::var_os("GOOSE_TEST_END").is_some() {
            // SAFETY: the handler is a function of this program
            assert_eq!(unsafe { atexit(crash) }, 0);
            end_now(143);
        }
        let ended = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "ending::tests::the_end_runs_no_exit_handler",
                "--test-threads=1",
            ])
            .env("GOOSE_TEST_END", "1")
            .status()
            .unwrap();
        assert_eq!(ended.code(), Some(143), "{ended}");
    }
}
