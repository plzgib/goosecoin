//! The wallet's own updates (g's release key hardening, card 08:46 UTC 12-02), with the rules of
//! [`goose_update`]: every release must be in the public release log, an automatic install waits (20 minutes
//! on the test network, a day on mainnet) from when this wallet first saw it (the person can click "Update
//! now"), and what is installed is exactly the signed file. The new program is put in place, and the wallet
//! restarts into it once it is idle: no send on its way, and not a password wallet that is open (a restart
//! would lock it). Mining and science carry on as they were; science that was off stays off (crate::backend, `restart.json`).
//!
//! Only release builds update themselves (built with `GOOSE_UPDATES=on`). A build from source makes no
//! update request at all. Requests go through the proxy setting like everything else (docs/RELEASES.md).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use goose_node::net::client::fetch_bytes;
use goose_node::net::limits::NetLimits;
use goose_update::{official, Checkpoint, Decision, Installed, Key, Launch, Log, Seen, Version};
use serde_json::{json, Value};

/// The first look at the log, this long after start. After it the wallet looks every
/// [`official::check_seconds`]: on the test network every 10 minutes, so with its 20-minute wait a published
/// release is installed within the hour (the log append and GitHub's 5-minute cache, about 10 minutes, one
/// look to see it, the wait, one more look to install it); on mainnet every hour, inside a day's wait.
pub const FIRST_CHECK_SECONDS: u64 = 120;
/// A new program counts as healthy after running this long (see [`goose_update::Launch`]).
pub const HEALTHY_AFTER_SECONDS: u64 = 60;
/// "Check now" at most this often.
pub const MANUAL_GAP_SECONDS: u64 = 60;

/// This build updates itself only when the release build says so.
pub fn enabled() -> bool {
    option_env!("GOOSE_UPDATES") == Some("on")
}

/// Where the updates come from. [`Sources::official`] for the project's own builds; tests use their own.
#[derive(Clone, Debug)]
pub struct Sources {
    pub log_url: String,
    pub releases_url: String,
    pub root_key: Box<Key>,
    /// The only key that may sign a key move, when there is one.
    pub recovery_key: Option<Box<Key>>,
    pub log_name: String,
    /// The manifest's file name on a release.
    pub manifest: String,
    pub package: Option<String>,
    /// The log as this build knew it ([`official::CHECKPOINT`]).
    pub checkpoint: Option<Checkpoint>,
    /// How long an automatic install waits after this wallet first saw a release
    /// ([`official::auto_install_seconds`]: 20 minutes on the test network, a day on mainnet).
    pub auto_install_seconds: u64,
    /// How often the wallet looks at the log ([`official::check_seconds`]).
    pub check_seconds: u64,
    /// Tests only: plain http to this computer. Otherwise every request (redirects too) is https to
    /// github.com or *.githubusercontent.com.
    pub local_test: bool,
}

impl Sources {
    pub fn official() -> Sources {
        Sources {
            log_url: official::LOG_URL.into(),
            releases_url: official::RELEASES_URL.into(),
            root_key: Box::new(official::root_key().expect("the root key")),
            recovery_key: official::recovery_key().map(Box::new),
            log_name: official::LOG_NAME.into(),
            manifest: official::MANIFEST.into(),
            package: goose_update::platform_package().map(str::to_string),
            checkpoint: official::checkpoint(),
            auto_install_seconds: official::auto_install_seconds(),
            check_seconds: official::check_seconds(),
            local_test: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Status {
    state: &'static str,
    latest: Option<String>,
    ready_at: Option<u64>,
    note: String,
    checked_at: Option<u64>,
    withdrawn: bool,
    /// "Update now" may install the waiting version (not while a key move is less than a week old).
    hand_ok: bool,
}

pub struct Updater {
    dir: PathBuf,
    src: Sources,
    exe: Option<PathBuf>,
    current: Version,
    on: bool,
    st: Mutex<Status>,
    busy: AtomicBool,
    last: AtomicU64,
    changed: AtomicBool,
    /// "Update now" was clicked for this version.
    by_hand: Mutex<Option<String>>,
    /// The version put in place this run (it starts next time): never downloaded twice.
    installed: Mutex<Option<Version>>,
    /// When this run started (ms): a check after an install counts only for a run started after it.
    started_ms: u64,
    /// The old program was put back at this start (the new one would not start): restart into it.
    rolled_back: AtomicBool,
    /// What this start found (a put back, a refused version): shown in front of every later note of this run, so
    /// that the first look's "Version X is out" does not hide it (spaceship test of PR 132).
    start_note: String,
    /// This run was marked healthy already.
    healthy: AtomicBool,
    /// `launch.json` could not be read or saved: refuse new installs instead of looping without a refusal record.
    launch_blocked: AtomicBool,
}

const LAUNCH_FILE: &str = "launch.json";

/// Reads and strictly decodes `launch.json`, distinguishing a missing file (fresh start) from an unreadable
/// or malformed file, which must fail closed rather than losing refusal or failure counts.
fn read_launch_checked(dir: &std::path::Path) -> Result<Launch, String> {
    match std::fs::read(dir.join(LAUNCH_FILE)) {
        Ok(b) => Launch::try_from_bytes(&b).map_err(|e| format!("cannot read {LAUNCH_FILE}: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Launch::default()),
        Err(e) => Err(format!("cannot read {LAUNCH_FILE}: {e}")),
    }
}

#[cfg(test)]
fn read_launch(dir: &std::path::Path) -> Launch {
    read_launch_checked(dir).unwrap_or_default()
}

/// A lock that a panic elsewhere never poisons for good (as backend.rs does).
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> u64 {
    now_ms() / 1000
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The bounds for update downloads: slower links (a proxy, Tor) get minutes, not seconds.
fn limits() -> NetLimits {
    NetLimits {
        client_head_seconds: 20.0,
        client_body_seconds: 300.0,
        client_total_seconds: 600.0,
        ..NetLimits::default()
    }
}

fn is_loopback(host: &str) -> bool {
    host == "127.0.0.1" || host == "localhost"
}

/// The hosts update requests may reach (redirects included): GitHub's pages and its file hosts.
fn github_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    h == "github.com" || (h.ends_with(".githubusercontent.com") && h.len() > ".githubusercontent.com".len())
}

/// `https://host[:port]/path` to GitHub (with `local_test`: plain http to this computer only).
fn split(url: &str, local_test: bool) -> Result<(String, String, u16, String), String> {
    let (scheme, rest) = url.split_once("://").ok_or("not an address")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
            (h.to_string(), p.parse::<u16>().map_err(|_| "a bad port")?)
        }
        _ => (hostport.to_string(), if scheme == "https" { 443 } else { 80 }),
    };
    let host_ok = !host.is_empty() && host.bytes().all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c));
    let path_ok = path.len() <= 4096 && path.bytes().all(|c| c.is_ascii_graphic());
    if !host_ok || !path_ok {
        return Err("not an address the wallet fetches".into());
    }
    match scheme {
        "https" if github_host(&host) && port == 443 => {}
        "http" if local_test && is_loopback(&host) => {}
        "https" | "http" => return Err(format!("updates come only from GitHub over https, not {host}")),
        _ => return Err("updates come only over https".into()),
    }
    Ok((scheme.to_string(), host, port, path.to_string()))
}

/// One file, following at most 5 redirects (release downloads redirect to GitHub's file host).
pub fn get(url: &str, max: usize, local_test: bool) -> Result<Vec<u8>, String> {
    let lim = limits();
    let mut url = url.to_string();
    for _ in 0..6 {
        let (scheme, host, port, path) = split(&url, local_test)?;
        let (status, body, location) = fetch_bytes(&scheme, &host, port, &path, max, &lim)
            .map_err(|e| format!("{host}: {} {}", e.kind, e.detail))?;
        if let Some(l) = location {
            url = if l.starts_with('/') {
                format!("{scheme}://{host}:{port}{l}")
            } else {
                l
            };
            continue;
        }
        if status != 200 {
            return Err(format!("{host} answered {status}"));
        }
        return Ok(body);
    }
    Err("too many redirects".into())
}

impl Updater {
    pub fn new(dir: PathBuf, src: Sources, exe: Option<PathBuf>, current: &str, on: bool) -> Arc<Updater> {
        Self::with_launch(dir, src, exe, current, on, true)
    }

    /// [`Updater::new`]; `count_start` false for a look (`--check`), which is no start of the program.
    pub fn with_launch(
        dir: PathBuf,
        src: Sources,
        exe: Option<PathBuf>,
        current: &str,
        on: bool,
        count_start: bool,
    ) -> Arc<Updater> {
        let current = Version::parse(current).unwrap_or(Version(0, 0, 0));
        // a build without a real version number (0.0.0) never updates itself, nor does one built without
        // GOOSE_UPDATES=on (a plain `cargo build`)
        let on = on && src.package.is_some() && exe.is_some() && current != Version(0, 0, 0);
        let mut rolled_back = false;
        let mut launch_blocked = false;
        let mut note = String::new();
        if on {
            if let Some(e) = &exe {
                goose_update::clean_old(e);
                // an installed version that never ran well, start after start: the old program goes back
                match read_launch_checked(&dir) {
                    Ok(mut l) => {
                        if count_start && l.start(current) {
                            match goose_update::put_back(e) {
                                Ok(()) => {
                                    l.refuse(current);
                                    rolled_back = true;
                                    note = format!("Version {current} would not run well on this computer, so the wallet put the previous version back. It will not install {current} again.");
                                }
                                Err(why) => note = format!("Version {current} would not run well and the previous version could not be put back ({why}). Download the wallet from the release page."),
                            }
                        }
                        // the new version would not start at the last restart and this older one was put back: said once
                        if let Some(v) = l.put_back.filter(|&v| v > current) {
                            if count_start {
                                l.put_back = None;
                            }
                            if note.is_empty() {
                                note = if l.refused.contains(&v) {
                                    format!("Version {v} did not start on this computer, so the wallet put version {current} back. It will not install {v} again.")
                                } else {
                                    format!("Version {v} did not start on this computer, so the wallet put version {current} back. It tries {v} again at a later look.")
                                };
                            }
                        }
                        if count_start && goose_update::save(&dir.join(LAUNCH_FILE), &l.to_bytes()).is_err() {
                            launch_blocked = true;
                        }
                    }
                    Err(_) => {
                        launch_blocked = true;
                    }
                }
            }
        }
        let start_note = if on { note.clone() } else { String::new() };
        let note = if on {
            note
        } else {
            "This build does not update itself: a new version is a download from the project's release page."
                .to_string()
        };
        // off the test network a day's wait and an hourly look, whoever made these Sources (issue 193)
        let mut src = src;
        if !src.local_test && !official::is_test_network() {
            src.auto_install_seconds = src
                .auto_install_seconds
                .max(goose_update::MAINNET_MIN_AUTO_INSTALL_SECONDS);
            src.check_seconds = src.check_seconds.min(goose_update::MAINNET_MAX_CHECK_SECONDS);
        }
        let check_seconds = src.check_seconds;
        Arc::new(Updater {
            dir,
            src,
            exe,
            current,
            on,
            st: Mutex::new(Status {
                state: if on { "not checked yet" } else { "off" },
                latest: None,
                ready_at: None,
                note,
                checked_at: None,
                withdrawn: false,
                hand_ok: false,
            }),
            busy: AtomicBool::new(false),
            // the first look a little after start, not during it
            last: AtomicU64::new(now().saturating_sub(check_seconds) + FIRST_CHECK_SECONDS),
            changed: AtomicBool::new(false),
            by_hand: Mutex::new(None),
            installed: Mutex::new(None),
            started_ms: now_ms(),
            rolled_back: AtomicBool::new(rolled_back),
            start_note,
            healthy: AtomicBool::new(false),
            launch_blocked: AtomicBool::new(launch_blocked),
        })
    }

    /// This program has run well: a start that comes after a crash loop no longer counts toward a roll back.
    fn mark_healthy(&self) {
        if self.on && !self.healthy.swap(true, Ordering::AcqRel) {
            match read_launch_checked(&self.dir) {
                Ok(mut l) => {
                    if l.mark_healthy(self.current)
                        && goose_update::save(&self.dir.join(LAUNCH_FILE), &l.to_bytes()).is_err()
                    {
                        self.launch_blocked.store(true, Ordering::Release);
                    }
                }
                Err(_) => {
                    self.launch_blocked.store(true, Ordering::Release);
                }
            }
        }
    }

    /// The wallet quits of its own accord: that start was fine.
    pub fn quit_ok(&self) {
        self.mark_healthy();
    }

    /// `update.check`'s answer.
    pub fn status(&self) -> Value {
        let s = lock(&self.st).clone();
        // once a newer version is in place the old story is over: its own note says what happens next
        let note = if self.start_note.is_empty() || s.state == "installed" || s.note.contains(&self.start_note) {
            s.note
        } else if s.note.is_empty() {
            self.start_note.clone()
        } else {
            format!("{} {}", self.start_note, s.note)
        };
        json!({"version": self.current.to_string(), "state": s.state, "latest": s.latest, "ready_at": s.ready_at,
               "note": note, "checked_at": s.checked_at, "withdrawn": s.withdrawn,
               "update_now": s.state == "waiting" && s.hand_ok})
    }

    /// A new version was put in place by this run: the wallet restarts into it when it is idle
    /// ([`crate::backend::Backend::restart_due`]).
    pub fn restart_wanted(&self) -> bool {
        self.on && (lock(&self.installed).is_some() || self.rolled_back.load(Ordering::Acquire))
    }

    /// The program this run started from, where an update is put: what a restart starts.
    pub fn program(&self) -> Option<PathBuf> {
        self.exe.clone()
    }

    /// The program this run put in place would not start at the restart (it was tried a few times): the old
    /// program goes back, so the person has a working wallet at once. That counts as one failed start of the new
    /// version ([`goose_update::Launch::failed_start`]): a later look installs it again, and it is refused only once
    /// its tries are used up. True when the old program is back in place (then start it). The next start says
    /// so on the screen. (Idea from SidGrip, community PR #74.)
    pub fn put_back_after_failed_start(&self) -> bool {
        let (Some(v), Some(exe)) = (*lock(&self.installed), &self.exe) else {
            return false;
        };
        if let Err(why) = goose_update::put_back(exe) {
            eprintln!("the previous version could not be put back ({why})");
            return false;
        }
        *lock(&self.installed) = None;
        let mut l = match read_launch_checked(&self.dir) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("could not note the failed start ({e})");
                self.launch_blocked.store(true, Ordering::Release);
                return true;
            }
        };
        l.failed_start(v);
        if let Err(e) = goose_update::save(&self.dir.join(LAUNCH_FILE), &l.to_bytes()) {
            eprintln!("could not note the failed start ({e})");
            self.launch_blocked.store(true, Ordering::Release);
        }
        true
    }

    /// True once after the status changed (the backend sends the `update` event).
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }

    fn set(&self, f: impl FnOnce(&mut Status)) {
        let mut s = lock(&self.st);
        let before = s.clone();
        f(&mut s);
        if *s != before {
            self.changed.store(true, Ordering::Release);
        }
    }

    /// From the backend's tick: a look at the log every [`Sources::check_seconds`], in the background.
    pub fn tick(self: &Arc<Self>) {
        if now_ms() >= self.started_ms + HEALTHY_AFTER_SECONDS * 1000 {
            self.mark_healthy();
        }
        if self.on && now() >= self.last.load(Ordering::Acquire) + self.src.check_seconds {
            self.start(false);
        }
    }

    /// `update.check`: look now (at most once a minute), answer with what is known so far.
    pub fn check_now(self: &Arc<Self>) -> Value {
        if self.on && now() >= self.last.load(Ordering::Acquire) + MANUAL_GAP_SECONDS {
            self.start(false);
        }
        self.status()
    }

    /// `update.now`: the person clicked "Update now": install the newest release without the wait.
    pub fn install_now(self: &Arc<Self>) -> Result<Value, String> {
        if !self.on {
            return Err(lock(&self.st).note.clone());
        }
        if self.busy.load(Ordering::Acquire) {
            return Err("the wallet is looking for updates right now: try again in a moment".into());
        }
        let (latest, waiting, hand_ok) = {
            let s = lock(&self.st);
            (s.latest.clone(), s.state == "waiting", s.hand_ok)
        };
        if waiting && !hand_ok {
            return Err(
                "the release key moved less than a week ago: this version installs by itself when the week is over"
                    .into(),
            );
        }
        if let Some(pending) = *lock(&self.installed) {
            return Err(format!(
                "version {pending} is already installed: the wallet restarts into it when no send is on its way"
            ));
        }
        match latest {
            Some(v) => *lock(&self.by_hand) = Some(v),
            None => return Err("there is no newer version to install".into()),
        }
        self.start(true);
        Ok(self.status())
    }

    fn start(self: &Arc<Self>, by_hand: bool) {
        if self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        self.last.store(now(), Ordering::Release);
        self.set(|s| s.state = "checking");
        let me = self.clone();
        std::thread::spawn(move || {
            let r = me.run(by_hand, now());
            me.set(|s| {
                s.checked_at = Some(now());
                if let Err(e) = r {
                    let (state, note) = e;
                    s.state = state;
                    s.note = note;
                }
            });
            me.busy.store(false, Ordering::Release);
        });
    }

    /// A release put in place this run, but withdrawn in the log before the restart: the old program goes back
    /// and the wallet does not restart into the withdrawn one (the old program is still the one running).
    fn undo_if_withdrawn(&self, log: &Log, seen: &mut Seen) {
        let (Some(v), Some(exe)) = (*lock(&self.installed), &self.exe) else {
            return;
        };
        if log.withdrawn(v).is_none() || goose_update::put_back(exe).is_err() {
            return;
        }
        *lock(&self.installed) = None;
        seen.installed = None;
        match read_launch_checked(&self.dir) {
            Ok(mut l) => {
                l.refuse(v);
                if goose_update::save(&self.dir.join(LAUNCH_FILE), &l.to_bytes()).is_err() {
                    self.launch_blocked.store(true, Ordering::Release);
                }
            }
            Err(_) => {
                self.launch_blocked.store(true, Ordering::Release);
            }
        }
    }

    /// One look at the log, and an install when the rules say so. Runs on its own thread.
    pub fn run(&self, by_hand: bool, t: u64) -> Result<(), (&'static str, String)> {
        let offline = |e: String| ("offline", format!("Could not reach the release log: {e}"));
        let refused = |e: String| ("refused", format!("Updates are stopped: {e}"));
        let local = self.src.local_test;
        let text = get(&self.src.log_url, goose_update::MAX_LOG_BYTES, local).map_err(offline)?;
        let log = Log::parse(
            &text,
            &self.src.root_key,
            self.src.recovery_key.as_deref(),
            &self.src.log_name,
        )
        .map_err(refused)?;
        let file = self.dir.join("update.json");
        // what this wallet saw before: a file that is there but unreadable stops updates (forgetting it
        // would accept a rewritten log); only a missing file is a fresh start
        let mut seen = match std::fs::read(&file) {
            Ok(b) => Seen::from_bytes(&b).map_err(|e| {
                (
                    "refused",
                    format!(
                        "Updates are stopped: {e} ({}). Delete that file to start again.",
                        file.display()
                    ),
                )
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Seen::default(),
            Err(e) => return Err(("failed", format!("cannot read {}: {e}", file.display()))),
        };
        seen.take_in(&log, t, self.src.checkpoint.as_ref()).map_err(refused)?;
        self.undo_if_withdrawn(&log, &mut seen);
        // the first look after an install: the program now running must be the version put in place (not
        // in the run that installed it, which keeps running the old program)
        let program = self.exe.as_ref().map(|e| e.display().to_string()).unwrap_or_default();
        let not_again = match (*lock(&self.installed), &self.exe) {
            (None, Some(exe)) => seen.installed_mismatch(self.current, &program, self.started_ms, || {
                std::fs::read(exe).ok().map(|b| goose_update::sha256(&b))
            }),
            _ => None,
        };
        let save = |seen: &Seen| {
            goose_update::save(
                &file,
                (serde_json::to_string_pretty(&seen.to_json()).unwrap() + "\n").as_bytes(),
            )
        };
        save(&seen).map_err(|e| ("failed", e))?;
        let withdrawn = log.withdrawn(self.current).is_some();
        let wanted = if by_hand { lock(&self.by_hand).take() } else { None };
        let d = goose_update::decide_after(&log, &seen, self.current, t, by_hand, self.src.auto_install_seconds);
        let named = match &d {
            Decision::UpToDate => None,
            Decision::Waiting { release, .. } | Decision::Install { release, .. } => Some(release.version),
        };
        if let Some(x) = not_again.filter(|x| named == Some(*x)) {
            return Err((
                "refused",
                format!(
                    "Version {x} was installed, but the program that started next says it is version {}: that release does not hold the program it names. The wallet will not install {x} again and waits for a newer version.",
                    self.current
                ),
            ));
        }
        let launch = read_launch_checked(&self.dir).map_err(|e| {
            self.launch_blocked.store(true, Ordering::Release);
            ("failed", e)
        })?;
        if let Some(x) = named.filter(|x| launch.refused.contains(x)) {
            // the start note of this run already says it was put back and is not installed again: say only the rest
            let note = if self.start_note.contains(&format!("will not install {x} again")) {
                "The wallet waits for a newer version.".to_string()
            } else {
                format!("Version {x} would not run well on this computer and was put back. The wallet will not install {x} again and waits for a newer version.")
            };
            return Err(("refused", note));
        }
        // If an update was already installed in this run and awaits a restart, report that pending version
        // before handling Waiting/Install for any newer release: never overwrite `.prev` (known-good running
        // binary) with an untested intermediate binary, and never claim a newer release is already installed.
        if let Some(pending) = *lock(&self.installed) {
            let p_str = pending.to_string();
            let note = match named {
                Some(newer) if newer != pending => format!(
                    "Version {p_str} is already installed and waiting for a restart (version {newer} is also out and installs after the restart)."
                ),
                _ => format!(
                    "Version {p_str} is installed and checked. The wallet restarts into it when no send is on its way (mining and science carry on as they were)."
                ),
            };
            self.set(|s| {
                *s = Status {
                    state: "installed",
                    latest: Some(p_str.clone()),
                    ready_at: None,
                    note,
                    checked_at: s.checked_at,
                    withdrawn,
                    hand_ok: false,
                };
            });
            return Ok(());
        }
        let release = match d {
            Decision::UpToDate => {
                self.set(|s| {
                    *s = Status {
                        state: "up to date",
                        latest: None,
                        ready_at: None,
                        note: String::new(),
                        checked_at: s.checked_at,
                        withdrawn,
                        hand_ok: false,
                    };
                    if withdrawn {
                        s.note = "This version was withdrawn in the release log; no newer one is out yet.".into();
                    }
                });
                return Ok(());
            }
            Decision::Waiting {
                release,
                ready_at,
                hand_ok,
            } => {
                let v = release.version.to_string();
                let note = if hand_ok {
                    format!(
                        "Version {v} is in the public release log. It installs by itself {} after this wallet first saw it, or now if you click Update now.",
                        goose_update::wait_words(self.src.auto_install_seconds)
                    )
                } else {
                    format!("Version {v} is signed by a new release key. After a key move every wallet waits a week before installing, so people have time to check the move was real.")
                };
                self.set(|s| {
                    *s = Status {
                        state: "waiting",
                        latest: Some(v.clone()),
                        ready_at: Some(ready_at),
                        note,
                        checked_at: s.checked_at,
                        withdrawn,
                        hand_ok,
                    }
                });
                return Ok(());
            }
            Decision::Install { release, .. } => release,
        };
        let v = release.version.to_string();
        if self.launch_blocked.load(Ordering::Acquire) {
            return Err((
                "failed",
                format!("Version {v} was not installed: {LAUNCH_FILE} could not be saved"),
            ));
        }
        // "Update now" installs only the version the person saw on the screen
        if by_hand && wanted.as_deref() != Some(v.as_str()) {
            self.set(|s| {
                s.state = "waiting";
                s.latest = Some(v.clone());
                s.note = format!("The newest version is now {v}: look, then click Update now again.");
            });
            return Ok(());
        }
        self.set(|s| {
            s.state = "installing";
            s.latest = Some(v.clone());
            s.withdrawn = withdrawn;
        });
        let fail = |e: String| ("failed", format!("Version {v} was not installed: {e}"));
        // a program folder the wallet cannot write (a system install) is found before any download
        let exe = self.exe.as_ref().ok_or_else(|| fail("no program path".into()))?;
        goose_update::can_install(exe).map_err(|e| fail(format!("{e}. Download it from the release page instead.")))?;
        let base = format!("{}{}/", self.src.releases_url, release.tag);
        let m = &self.src.manifest;
        let man = get(&format!("{base}{m}"), goose_update::MAX_MANIFEST_BYTES, local).map_err(&fail)?;
        let sig = get(&format!("{base}{m}.sig"), goose_update::MAX_SIG_FILE_BYTES, local).map_err(&fail)?;
        let pkg = self.src.package.as_deref().unwrap_or_default();
        let p = goose_update::check_manifest(&man, &sig, &release, pkg, &self.src.releases_url).map_err(refused)?;
        let bytes = get(&p.url, p.size as usize, local).map_err(&fail)?;
        goose_update::check_package(&bytes, &p).map_err(refused)?;
        let launch_path = self.dir.join(LAUNCH_FILE);
        let mut l = read_launch_checked(&self.dir).map_err(|e| {
            self.launch_blocked.store(true, Ordering::Release);
            fail(e)
        })?;
        // Persist the updated launch record BEFORE swapping the executable so rollback tracking is already
        // durable on disk at the instant the swap lands; restore the previous record if install() fails.
        let prev_launch = l.clone();
        l.installed(release.version);
        goose_update::save(&launch_path, &l.to_bytes()).map_err(|e| {
            self.launch_blocked.store(true, Ordering::Release);
            fail(e)
        })?;
        if let Err(e) = goose_update::install(exe, &bytes) {
            if let Err(re) = goose_update::save(&launch_path, &prev_launch.to_bytes()) {
                self.launch_blocked.store(true, Ordering::Release);
                return Err(fail(format!("{e} (and could not restore {LAUNCH_FILE}: {re})")));
            }
            return Err(fail(e));
        }
        *lock(&self.installed) = Some(release.version);
        // checked at the next start's first look; a failed write only loses that check
        seen.installed = Some(Installed {
            version: release.version,
            program,
            sha256: goose_update::sha256(&bytes),
            at_ms: now_ms(),
        });
        let _ = save(&seen);
        self.set(|s| {
            s.state = "installed";
            s.ready_at = None;
            s.note = format!("Version {v} is installed and checked. The wallet restarts into it when no send is on its way (mining and science carry on as they were).");
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(
            split("https://github.com/4gary/goose3/releases/download/t/f", false).unwrap(),
            (
                "https".into(),
                "github.com".into(),
                443,
                "/4gary/goose3/releases/download/t/f".into()
            )
        );
        assert_eq!(split("http://127.0.0.1:8080/x", true).unwrap().2, 8080);
        assert!(split("https://release-assets.githubusercontent.com/a?b=c", false).is_ok());
        for bad in [
            "http://127.0.0.1:8080/x",
            "http://github.com/x",
            "https://github.com:8443/x",
            "https://evil.example/x",
            "https://githubusercontent.com.evil.example/x",
            "https://.githubusercontent.com/x",
            "ftp://a/b",
            "https://a b/c",
            "https://user@host/x",
            "https://h/a b",
            "github.com/x",
        ] {
            assert!(split(bad, false).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_new_program_that_will_not_start_puts_the_old_one_back_without_refusing_it() {
        let dir = std::env::temp_dir().join(format!("goose-update-failed-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("goosecoin-wallet");
        let prev = dir.join("goosecoin-wallet.prev");
        let u = Updater::with_launch(dir.clone(), Sources::official(), Some(exe.clone()), "1.0.0", false, false);
        // nothing put in place this run: nothing to put back
        assert!(!u.put_back_after_failed_start());
        std::fs::write(&exe, b"new program").unwrap();
        std::fs::write(&prev, b"old program").unwrap();
        *lock(&u.installed) = Some(Version(1, 0, 1));
        let mut l = read_launch(&dir);
        l.installed(Version(1, 0, 1));
        goose_update::save(&dir.join(LAUNCH_FILE), &l.to_bytes()).unwrap();
        assert!(u.put_back_after_failed_start());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old program");
        let l = read_launch(&dir);
        assert!(l.refused.is_empty(), "one failed start never refuses a version");
        assert_eq!((l.version, l.failed, l.put_back), (Some(Version(1, 0, 1)), 1, Some(Version(1, 0, 1))));
        assert!(lock(&u.installed).is_none() && !u.put_back_after_failed_start(), "only once");
        // the old program's next start says what happened (updates on: a package name and a real version)
        let mut src = Sources::official();
        src.package = Some("goosecoin-wallet-test.zip".into());
        let old = Updater::with_launch(dir.clone(), src.clone(), Some(exe.clone()), "1.0.0", true, true);
        assert!(lock(&old.st).note.contains("Version 1.0.1 did not start"), "{}", lock(&old.st).note);
        // the first look of that run finds 1.0.1 again and writes its own note: the put back is still said first
        old.set(|s| {
            s.state = "waiting";
            s.note = "Version 1.0.1 is in the public release log.".into();
        });
        let n = old.status()["note"].as_str().unwrap().to_string();
        assert!(n.starts_with("Version 1.0.1 did not start") && n.ends_with("is in the public release log."), "{n}");
        old.set(|s| s.note.clear());
        assert!(old.status()["note"].as_str().unwrap().starts_with("Version 1.0.1 did not start"));
        old.set(|s| {
            s.state = "installed";
            s.note = "Version 1.0.2 is installed and checked.".into();
        });
        assert_eq!(old.status()["note"], "Version 1.0.2 is installed and checked.");
        // said once: the start after that says nothing, and a copy of 1.0.1 that starts never says it
        assert!(read_launch(&dir).put_back.is_none());
        let again = Updater::with_launch(dir.clone(), src.clone(), Some(exe.clone()), "1.0.0", true, true);
        assert!(!lock(&again.st).note.contains("did not start"));
        assert!(!again.status()["note"].as_str().unwrap().contains("did not start"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
