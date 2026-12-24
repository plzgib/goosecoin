//! One wallet at a time on a data folder (issue #132). A wallet that closed its window keeps running in the
//! tray, so a second start must not open a second wallet on the same folder: it asks the running one to show its
//! window and ends. No network listener, no socket (the wallet has none for the UI and must not get one):
//!
//! - `wallet.lock` in the data folder is locked by the running wallet for as long as it lives (the system
//!   releases the lock when the program ends, however it ends, so a crash leaves nothing stale behind);
//! - `show.request` is the note a second start leaves there; the running wallet looks for it every half second
//!   (`shell.rs`), removes it and shows its window. A wallet that is quitting stops reading it (`mark_quitting`),
//!   so that a note is never lost to a wallet that is about to end.

use std::fs::{File, TryLockError};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const LOCK: &str = "wallet.lock";
const REQUEST: &str = "show.request";

/// The lock this program holds (kept for as long as it runs).
static HELD: Mutex<Option<File>> = Mutex::new(None);

/// This wallet is quitting (the lock is held for the few seconds that closing takes).
static QUITTING: AtomicBool = AtomicBool::new(false);

#[derive(Debug, PartialEq, Eq)]
pub enum Claim {
    /// This program is the wallet of the folder now.
    Mine,
    /// Another wallet runs on the folder.
    Running,
}

/// Claims the data folder for this program, making the folder if it is not there. A file system that cannot lock
/// files claims it without a lock (the second start is then not noticed, as before this existed).
pub fn claim(data: &Path) -> Result<Claim, String> {
    crate::backend::make_data_dir(data)?;
    let f = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join(LOCK))
        .map_err(|e| format!("cannot open the wallet's lock file: {e}"))?;
    match f.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(Claim::Running),
        Err(TryLockError::Error(_)) => return Ok(Claim::Mine),
    }
    // a note left by a start that found nobody home is not for this wallet
    let _ = std::fs::remove_file(data.join(REQUEST));
    *HELD.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    Ok(Claim::Mine)
}

/// Lets go of the folder at once: the update's restart does this before the new program starts, so that the new
/// program is not taken for a second wallet.
pub fn release() {
    if let Some(f) = HELD.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = f.unlock();
    }
}

/// This wallet is quitting: it no longer answers notes, so that a second start leaves its note for the wallet it
/// starts instead.
pub fn mark_quitting() {
    QUITTING.store(true, Ordering::SeqCst);
}

/// Leaves the running wallet the note to show its window. A link or any other file already at the note's place is
/// removed first, never followed or written through: the note is made new (`create_new` does not follow a link).
pub fn ask_to_show(data: &Path) -> Result<(), String> {
    use std::io::Write;
    let path = data.join(REQUEST);
    let _ = std::fs::remove_file(&path);
    File::options()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut f| f.write_all(b"show\n"))
        .map_err(|e| format!("cannot leave the note for the running wallet: {e}"))
}

/// Was a note left? Removes it: true for one look only. A note that is not a plain file (a link, a folder) is
/// never read through: a link is removed and counts for nothing. A quitting wallet leaves the note where it is.
pub fn take_request(data: &Path) -> bool {
    if QUITTING.load(Ordering::SeqCst) {
        return false;
    }
    let path = data.join(REQUEST);
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => std::fs::remove_file(&path).is_ok(),
        Ok(_) => {
            let _ = std::fs::remove_file(&path);
            false
        }
        Err(_) => false,
    }
}

fn request_waits(data: &Path) -> bool {
    std::fs::symlink_metadata(data.join(REQUEST)).is_ok()
}

/// A start: claims the folder, or, where another wallet holds it, leaves that wallet the note to show its window.
/// The holder may be a wallet that is quitting (the lock is held while it closes, about 15 s at worst), so for up to
/// `patience` the claim is tried again every 200 ms. Telling the two apart is cheap: a wallet that runs reads the
/// note within half a second (the note is gone: delivered, `Running`), while a quitting one no longer reads it
/// (`mark_quitting`) and lets go of the lock when it ends (the claim then succeeds and drops the old note).
/// If neither happens within `patience` the note is left for the running wallet and the start ends.
pub fn claim_or_ask(data: &Path, patience: Duration) -> Result<Claim, String> {
    if claim(data)? == Claim::Mine {
        return Ok(Claim::Mine);
    }
    ask_to_show(data)
        .map_err(|e| format!("the wallet is already running, and could not be asked to show its window: {e}"))?;
    let end = Instant::now() + patience;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(200));
        if claim(data)? == Claim::Mine {
            return Ok(Claim::Mine);
        }
        if !request_waits(data) {
            break;
        }
    }
    Ok(Claim::Running)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("goose-instance-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// One test for the three: they share the one lock this program holds.
    #[test]
    fn a_second_wallet_on_the_folder_asks_the_first_to_show_and_does_not_start() {
        let d = dir("two");
        assert_eq!(claim(&d).unwrap(), Claim::Mine);
        assert!(!take_request(&d), "no note yet");
        // another holder of the same file (a second program would be one): the folder is taken
        let other = File::options().write(true).open(d.join(LOCK)).unwrap();
        assert!(matches!(other.try_lock(), Err(TryLockError::WouldBlock)));
        ask_to_show(&d).unwrap();
        assert!(take_request(&d), "the running wallet finds the note");
        assert!(!take_request(&d), "and only once");
        // after a release a start gets the folder again, and a note left before it is not kept
        ask_to_show(&d).unwrap();
        release();
        assert!(other.try_lock().is_ok());
        other.unlock().unwrap();
        assert_eq!(claim(&d).unwrap(), Claim::Mine);
        assert!(!take_request(&d), "a stale note is dropped at the claim");
        release();

        // a link at the note's place is not written through or read through
        #[cfg(unix)]
        {
            let target = d.join("target.txt");
            std::fs::write(&target, b"keep").unwrap();
            std::os::unix::fs::symlink(&target, d.join(REQUEST)).unwrap();
            ask_to_show(&d).unwrap();
            assert_eq!(
                std::fs::read(&target).unwrap(),
                b"keep",
                "the link's target is untouched"
            );
            assert!(take_request(&d));
            std::os::unix::fs::symlink(&target, d.join(REQUEST)).unwrap();
            assert!(!take_request(&d), "a link is no note");
            assert!(!request_waits(&d), "and it is removed");
            assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        }

        // a start while the holder is quitting: it tries again and gets the folder when the holder lets go
        let d2 = dir("quitting");
        crate::backend::make_data_dir(&d2).unwrap();
        let holder = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(d2.join(LOCK))
            .unwrap();
        holder.lock().unwrap();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            holder.unlock().unwrap();
        });
        assert_eq!(claim_or_ask(&d2, Duration::from_secs(10)).unwrap(), Claim::Mine);
        t.join().unwrap();
        assert!(!request_waits(&d2), "the claim dropped the note it had left");
        release();
        // a holder that keeps the folder and does not read: the note stays, after the patience
        let holder = File::options().write(true).open(d2.join(LOCK)).unwrap();
        holder.lock().unwrap();
        assert_eq!(claim_or_ask(&d2, Duration::from_millis(600)).unwrap(), Claim::Running);
        assert!(request_waits(&d2));
        // a holder that reads the note at once: delivered, the start ends without waiting out the patience
        let reader = {
            let d2 = d2.clone();
            std::thread::spawn(move || {
                for _ in 0..100 {
                    std::thread::sleep(Duration::from_millis(50));
                    if take_request(&d2) {
                        return true;
                    }
                }
                false
            })
        };
        let t0 = Instant::now();
        assert_eq!(claim_or_ask(&d2, Duration::from_secs(20)).unwrap(), Claim::Running);
        assert!(t0.elapsed() < Duration::from_secs(10));
        assert!(reader.join().unwrap());
        holder.unlock().unwrap();
        let _ = std::fs::remove_dir_all(&d2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
