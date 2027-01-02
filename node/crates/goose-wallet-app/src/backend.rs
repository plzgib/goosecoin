//! The wallet behind the screens: every command of UI-CONTRACT.md, and the events. No window here,
//! so the whole of it runs in tests. The screens reach nothing but [`Backend::call`].
//!
//! - The Full wallet runs its own node in this process ([`crate::full`]) and asks it everything.
//! - The Mini wallet has no node: it asks the goose pool's node, says "reported by the pool" next to
//!   every balance (the maintainer's pick, 12-02), and mines for the pool with [`crate::light`].

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use zeroize::{Zeroize, Zeroizing};

use goose_node::net::mining::read_hello;
use goose_rules::params::Params;
use goose_wallet::keyfile;
use goose_wallet::keys::Keys;
use goose_wallet::node::NodeClient;
use goose_wallet::{addr, send, signin, words};

use crate::full::Trouble;
use crate::income;
use crate::pool_switch::{self, Step};
use crate::store::{Activity, Item, PendingBalance, Seen, Settings, OWED_BLOCKS};
use crate::tracker::{self, Status};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edition {
    Mini,
    Full,
}

impl Edition {
    pub fn name(self) -> &'static str {
        match self {
            Edition::Mini => "mini",
            Edition::Full => "full",
        }
    }
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Up to 40 of the characters the report desk takes in a short field (letters, digits, space and . _ + -).
fn field40(s: &str) -> String {
    let t: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || " ._+-".contains(*c))
        .collect();
    t.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(40)
        .collect()
}

/// A log line's leading UNIX time as a UTC clock ("1765100410 INFO x" -> "09:40:10 INFO x"), easier to read.
fn utc_clock(line: &str) -> String {
    match line.split_once(' ') {
        Some((t, rest)) if t.len() == 10 && t.bytes().all(|b| b.is_ascii_digit()) => {
            let s = t.parse::<u64>().unwrap_or(0) % 86400;
            format!("{:02}:{:02}:{:02} {rest}", s / 3600, s % 3600 / 60, s % 60)
        }
        _ => line.to_string(),
    }
}

/// A report as the person sees it before sending: the same parts the pool gets, as plain text.
fn report_preview(text: &str, os: &str, m: &Value) -> String {
    let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("");
    let mut p = format!("Bug report · app {VERSION} · {os}\n\nWhat went wrong:\n{text}\n");
    if !s("doing").is_empty() {
        p.push_str(&format!("\nWhat you were doing:\n{}\n", s("doing")));
    }
    p.push('\n');
    for (k, name) in [
        ("contact", "Discord"),
        ("edition", "Edition"),
        ("tab", "Tab"),
        ("mining", "Mining"),
        ("science", "Science"),
        ("chain", "Chain"),
        ("cpu", "CPU"),
    ] {
        if !s(k).is_empty() {
            p.push_str(&format!("{name}: {}\n", s(k)));
        }
    }
    if let Some(u) = m.get("uptime").and_then(Value::as_u64) {
        p.push_str(&format!("Uptime: {}\n", goose_node::net::desk::uptime_words(u)));
    }
    if !s("log").is_empty() {
        p.push_str(&format!(
            "\nRecent log ({} lines, scrubbed):\n{}\n",
            s("log").lines().count(),
            s("log")
        ));
    }
    p
}
/// The only links `app.open_link` opens: nothing else leaves the app.
pub const LINKS: [&str; 4] = [
    "https://kesslerathome.org/team_display.php?teamid=79",
    "https://github.com/plzgib/goosecoin",
    "https://www.plzgib.info/goosecoin/explorer/",
    "https://kesslerathome.org/signup.php",
];
/// A pool sign-in lasts this long and is signed again an hour before it ends.
pub const SIGNIN_HOURS: u64 = 6;
/// With the idle lock on (optional, off by default), the wallet locks after this long without use. Locking
/// stops mining, like the Lock button.
pub const IDLE_LOCK_SECONDS: u64 = 15 * 60;

/// A start on `net` when a plain start joins `default_net`: a program that joins a launch network by itself
/// (goosecoin-3 or goosecoin-main) refuses every other network (the test and rehearsal networks, and the other
/// launch network) unless the person said `--dev-test-net`, so a released wallet cannot be pointed at the wrong
/// chain by a stray flag. A program whose plain start is not a launch network (its constants not pinned)
/// refuses nothing here.
pub fn check_net(default_net: &str, net: &str, dev_test_net: bool) -> Result<(), String> {
    if net == default_net || dev_test_net || !is_launch_net(default_net) {
        return Ok(());
    }
    Err(format!(
        "this wallet joins {default_net} and refuses {net}: to join another network on purpose, start it with --dev-test-net"
    ))
}

/// The folder name (lowercase) a network's wallet data lives under.
pub fn data_folder_name(net: &str) -> &'static str {
    if net.starts_with("goosecoin-main") {
        "goosecoin"
    } else {
        "goosecoin-3"
    }
}

/// The two networks a released wallet joins by itself once its constants are pinned (06 §2).
pub fn is_launch_net(net: &str) -> bool {
    net == "goosecoin-3" || net == "goosecoin-main"
}

/// The public Rust test network's first block time and goose pool. The pool and fetcher addresses
/// are placeholders until the public services are set up (`.invalid` never resolves). A wallet started on
/// `goosecoin-3-test` with no test settings of its own joins it: no flags needed.
pub const TEST_NET_GENESIS: i128 = 1_796_216_400;
pub const TEST_NET_POOL: &str = "https://pool.goose3.invalid";
/// The test network's three fetchers (public test oracle keys), where Kessler link requests go.
pub const TEST_NET_FETCHERS: [&str; 3] = [
    "https://fetcher-a.goose3.invalid",
    "https://fetcher-b.goose3.invalid",
    "https://fetcher-c.goose3.invalid",
];

/// goosecoin-3's public services (the maintainer, 2026-12-04: names on plzgib.info, never a hosting provider's own
/// hostname). A wallet started on goosecoin-3 uses this goose pool unless the person set another, and
/// these three fetchers for the Kessler link unless the person set others.
pub const LAUNCH_POOL: &str = "https://pool.goose3.plzgib.info";
pub const LAUNCH_FETCHERS: [&str; 3] = [
    "https://fetcher-a.goose3.plzgib.info",
    "https://fetcher-b.goose3.plzgib.info",
    "https://fetcher-c.goose3.plzgib.info",
];

/// goosecoin-main's public services (names on plzgib.info, never a hosting provider's own hostname). A wallet
/// started on goosecoin-main uses this goose pool and these three fetchers unless the person set others.
pub const MAIN_POOL: &str = "https://pool.plzgib.info";
pub const MAIN_FETCHERS: [&str; 3] = [
    "https://fetcher-a.plzgib.info",
    "https://fetcher-b.plzgib.info",
    "https://fetcher-c.plzgib.info",
];

/// goosecoin-main's explorer server (a node started with `--explorer`; https), the one the website's Explorer reads too.
/// Only `explorer.read` asks it: balances, sends and mining never do.
pub const MAIN_EXPLORER: &str = "https://explorer-api.plzgib.info";

/// The goose pool a network's wallet uses until the person sets another.
pub fn default_pool(net: &str) -> Option<&'static str> {
    match net {
        "goosecoin-3-test" => Some(TEST_NET_POOL),
        "goosecoin-3" => Some(LAUNCH_POOL),
        "goosecoin-main" => Some(MAIN_POOL),
        _ => None,
    }
}

enum Platform {
    Windows,
    Linux,
    MacOs,
}

impl Platform {
    fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    fn science_availability(self) -> ScienceAvailability {
        let reason = match self {
            Self::MacOs => "Science is unavailable on macOS.",
            Self::Windows | Self::Linux => return ScienceAvailability::Enabled,
        };
        ScienceAvailability::Disabled { reason }
    }
}

#[derive(Clone, Copy)]
enum ScienceAvailability {
    Enabled,
    Disabled { reason: &'static str },
}

impl ScienceAvailability {
    fn disabled_reason(self) -> Option<&'static str> {
        match self {
            Self::Enabled => None,
            Self::Disabled { reason } => Some(reason),
        }
    }
}

pub struct Config {
    /// The way to start: None takes the saved `own_node` setting (one app, switched in Settings).
    pub edition: Option<Edition>,
    pub data: PathBuf,
    pub net: String,
    pub test_params: Vec<String>,
    pub genesis_time: Option<i128>,
    /// Full: the peers its node starts from.
    pub peers: Vec<String>,
    /// The goose pool's node (Mini: required; Full: mining for the pool instead of alone).
    pub pool_url: Option<String>,
    /// Full: peers on private addresses are allowed (tests on one machine).
    pub allow_private_peers: bool,
}

pub struct Backend {
    pub cfg: Config,
    pub p: Arc<Params>,
    science_availability: ScienceAvailability,
    file: PathBuf,
    /// Where a key file copy goes, best first; empty: the person's Documents folder, then their home folder.
    copy_dirs: Mutex<Vec<PathBuf>>,
    /// The last key file copy saved since the start: what `wallet.show_copy` shows.
    last_copy: Mutex<Option<PathBuf>>,
    /// Held from reading the key file to the end of writing it (make, recover, new password, a copy in or
    /// out): one
    /// writer at a time, so two calls never share the side file or seal over each other.
    file_lock: Mutex<()>,
    inner: Mutex<Inner>,
    events: Mutex<Vec<(String, Value)>>,
    engine: Mutex<Engine>,
    /// Held while the engine is changed for another (`switch`, `node.renew`): one change at a time.
    engine_gate: Mutex<()>,
    /// Why the wallet's own node did not start or stopped (`chain.status`), until it has run well for a while or
    /// light mode is chosen.
    trouble: Mutex<Option<Trouble>>,
    again: Mutex<Again>,
    /// The settings could not be saved as the wallet opened: said once more on the Wallet tab.
    save_note: Option<String>,
    /// Held through each mining start, stop or move (`apply_mining`) and the whole of a wallet lock: a move by the
    /// tick never lands after the person's stop and turns mining on again. Taken before `inner`, never inside it.
    mining_gate: Mutex<()>,
    /// When this wallet started: a bug report says how long it had been running.
    started: std::time::Instant,
    science: Arc<Mutex<crate::science::Watch>>,
    /// The GPU work dial: freezes and thaws the science program in slices (crate::throttle).
    throttle: Mutex<crate::throttle::Throttle>,
    /// Set as the wallet quits, before it waits for `science`: a look in progress gives up its BOINC call.
    science_abort: Arc<AtomicBool>,
    /// Kessler@Home sign-in, sign-out and team join on the bundled client (crate::account).
    account: Arc<crate::account::Account>,
    /// Set when the wallet is closing: from then on nothing gives BOINC's GPU back (a tick that is
    /// already under way ends without a look).
    closed: AtomicBool,
    /// The person just turned science on or resumed it (`science.set`), and no look has taken that in yet: a look
    /// on the science thread in between must not read the wallet's earlier stop as still standing.
    science_resume: AtomicBool,
    /// This start is a restart into an update and mining was on: it starts again as the wallet opens.
    restart_mining: AtomicBool,
    /// What the screens were last told about the key file (a `KeyFile`; the `key_file` event): said once each way.
    key_file_said: AtomicU8,
    /// The science thread could not be started: the tick looks at science instead.
    science_in_tick: AtomicBool,
    /// When the person last used the wallet (`app.touch`, or opening it): the idle lock counts from here.
    last_touch: AtomicU64,
    /// The wallet's own updates: the public release log and the day's wait (crate::update).
    update: Arc<crate::update::Updater>,
    link: Arc<Mutex<Link>>,
    /// One send at a time, so two never take the same nonce.
    sending: Mutex<()>,
    /// When the sends on their way are looked for next (crate::tracker).
    looks: Mutex<tracker::Schedule>,
    /// Native desktop faucet client (crate::faucet): never holds wallet keys or signs sends.
    faucet: crate::faucet::Faucet,
}

/// When an own node that is not running is started again by itself (`node_watch`): soon after the first failure, then
/// less and less often while the cause lasts.
#[derive(Default)]
struct Again {
    /// Failures since the node last ran well.
    failures: usize,
    /// Those of them where the store of a running node failed (a start that had to wait is not one).
    stops: usize,
    /// The next start, while the node is not running.
    at: Option<Instant>,
    /// When the node was started again after a failure.
    up: Option<Instant>,
}

/// The pauses, in seconds; the last one repeats.
const AGAIN_AFTER: [u64; 5] = [10, 30, 60, 120, 300];
/// A node started again is well once it has run this long: its trouble leaves the screen and the pauses start over. So is
/// a wallet that opened and mined by itself (`Settings::on_trial`).
const WELL_AFTER: Duration = Duration::from_secs(600);

impl Again {
    fn failed(&mut self) {
        let pause = AGAIN_AFTER[self.failures.min(AGAIN_AFTER.len() - 1)];
        *self = Again {
            failures: self.failures + 1,
            stops: self.stops,
            at: Some(Instant::now() + Duration::from_secs(pause)),
            up: None,
        };
    }
}

/// What runs below the wallet: its own node (Full) or the light member that uses the pool's node
/// (Mini). One app; `settings.set {own_node}` switches between them while it runs. A Full engine with no node in it
/// is an own node that is not running: `trouble` says why, and nobody else is asked in its place.
struct Engine {
    edition: Edition,
    full: Option<Arc<crate::full::FullNode>>,
    light: Option<Arc<crate::light::Light>>,
}

/// Why mining that is on is told again where to go (`refresh_mining`).
enum Tell {
    /// What runs below the wallet is new: it knows nothing of the mining yet.
    Engine,
    /// The built-in pool moved. Nothing to do when mining is not for it.
    PoolMove,
    /// The miner's sign-in is about to end. Nothing to do while it is still good.
    SignIn,
}

fn start_engine(cfg: &Config, p: &Arc<Params>, ed: Edition, pool: &str) -> Result<Engine, Trouble> {
    Ok(match ed {
        Edition::Full => Engine {
            edition: ed,
            full: Some(Arc::new(crate::full::FullNode::start(cfg, p.clone(), pool)?)),
            light: None,
        },
        Edition::Mini => Engine {
            edition: ed,
            full: None,
            light: Some(Arc::new(crate::light::Light::start(p.clone()))),
        },
    })
}

fn stop_engine(e: &Engine) {
    if let Some(l) = &e.light {
        l.stop();
    }
    if let Some(f) = &e.full {
        f.stop();
    }
}

/// The Kessler link (08 §10.4): the request this wallet hands to the fetchers until the chain shows
/// the link, and the keep records it sends while someone else's move of the account waits.
#[derive(Default)]
struct Link {
    /// (user ID, made, the signed request's bytes)
    request: Option<(u32, u64, Vec<u8>)>,
    sent_at: u64,
    kept_at: u64,
    /// What the fetchers said last, in plain words.
    heard: String,
    /// The science user that pays this wallet, as the chain shows it (`science` of /api/account).
    seen: Option<Value>,
    warned: bool,
    /// The same for the look of a locked wallet (`locked_look`): it says once that it cannot cancel the move.
    warned_locked: bool,
    /// When a locked wallet may look at the chain's entry again (0: at the next tick).
    locked_next: u64,
    /// When linking by itself (crate::account) was last started.
    auto_at: u64,
    /// The chain's view of this wallet has been read at least once this run (`seen` means something).
    viewed: bool,
    /// A sign-out was started: once it is over, a link still waiting for the code stops (`settle_sign_out`, #106).
    unlink_after_out: bool,
}

/// Linking by itself is tried again this often while it has not worked (Kessler@Home down, say).
const AUTO_LINK_SECONDS: u64 = 30 * 60;

const POOL_HEALTH_EVERY: u64 = 14; // just under the screen's 15 seconds, so its extra looks do not ask again
const POOL_HEALTH_SILENCE: u64 = 60;
const POOL_HEALTH_GAP: u64 = goose_node::mine::member::QUIET_GAP;

struct PoolProbe {
    result: Receiver<(bool, u64)>,
    current: bool,
}

#[derive(Default)]
struct PoolHealth {
    misses: Option<(u64, u64)>, // first and latest completed miss, in wall-clock seconds
    warned: bool,
    next: Option<u64>,
    probe: Option<PoolProbe>,
    // The switch may be trying a move. Follow the backup only once the miner takes it.
    backup_in_use: bool,
    backup_attempt: Option<u64>,
    backup_failed: Option<u64>,
    main_was_quiet: bool,
    test_time: Option<u64>,
}

impl PoolHealth {
    fn at(&self) -> u64 {
        self.test_time.unwrap_or_else(now)
    }

    fn reset(&mut self) {
        self.clear_evidence();
        self.next = None;
        self.main_was_quiet = false;
        // Keep the slot occupied until the old read ends, even after several source changes.
        if let Some(probe) = &mut self.probe {
            probe.current = false;
        }
    }

    fn set_backup(&mut self, in_use: bool) {
        if in_use != self.backup_in_use {
            self.backup_in_use = in_use;
            self.reset();
        }
    }

    fn url<'a>(&self, primary: &'a str, backup: Option<&'a str>) -> &'a str {
        backup.filter(|_| self.backup_in_use).unwrap_or(primary)
    }

    fn clear_evidence(&mut self) {
        self.misses = None;
        self.warned = false;
        self.clear_backup_attempts();
    }

    fn clear_backup_attempts(&mut self) {
        self.backup_attempt = None;
        self.backup_failed = None;
    }

    fn clamp_misses(&mut self, at: u64) {
        self.misses = self.misses.map(|(first, last)| (first.min(at), last.min(at)));
    }

    fn note(&mut self, answered: bool, at: u64) {
        if answered {
            self.clear_evidence();
        } else {
            self.clamp_misses(at);
            let first = self.misses.filter(|(_, last)| at - last <= POOL_HEALTH_GAP)
                .map_or(at, |(first, _)| first);
            self.misses = Some((first, at));
        }
    }

    fn backup_move_failed(&mut self, at: u64) {
        if self.backup_attempt == Some(at) {
            self.backup_failed = self.backup_attempt.take();
        }
    }

    fn collect(&mut self) {
        let Some(probe) = &self.probe else { return };
        match probe.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok((answered, at)) if probe.current => self.note(answered, at.min(self.at())),
            _ => {}
        }
        self.probe = None;
    }

    fn observe_main_quiet(&mut self, main_quiet: u64) {
        // A zero can mean the miner stopped calling, including when its own node lost sync.
        if self.main_was_quiet && main_quiet == 0 && self.backup_failed.is_none() && !self.warned {
            self.reset();
        }
        self.main_was_quiet = main_quiet > 0;
    }

    fn warning(&mut self, at: u64, own_node: bool, main_quiet: u64) -> Option<&'static str> {
        self.clamp_misses(at);
        self.backup_failed = self.backup_failed.map(|attempt| attempt.min(at));
        // A move from a previous silence cannot explain a new one, even if no look saw the pool recover.
        if main_quiet > 0 && self.backup_failed.is_some_and(|attempt| at - attempt >= main_quiet) {
            self.backup_failed = None;
        }
        let can_warn = if main_quiet > 0 {
            main_quiet >= POOL_HEALTH_SILENCE && self.backup_failed.is_some()
        } else {
            self.backup_attempt.is_none()
        };
        let silent = self.misses.is_some_and(|(first, last)| {
            last - first >= POOL_HEALTH_SILENCE && at - last <= POOL_HEALTH_GAP
        });
        self.warned |= can_warn && silent;
        self.warned.then_some(if own_node { "node" } else { "light" })
    }
}

#[cfg(test)]
mod pool_health_tests {
    use super::*;

    #[test]
    fn pool_health_waits_a_minute_and_the_next_answer_restarts_the_wait() {
        let mut health = PoolHealth::default();
        let at = 1000;
        let after = |seconds| at + seconds;
        health.note(false, at);
        health.note(false, after(59));
        assert_eq!(health.warning(after(59), false, 0), None);
        assert_eq!(
            health.warning(after(60), false, 0),
            None,
            "no miss spanning a minute yet"
        );
        health.note(false, after(60));
        assert_eq!(health.warning(after(60), false, 0), Some("light"));
        assert_eq!(health.warning(after(60), true, 0), Some("node"));
        assert_eq!(health.warning(after(121), false, 0), Some("light"), "a gap cannot clear the bar");
        health.note(true, after(122));
        assert_eq!(health.warning(after(122), false, 0), None);
        health.note(false, after(123));
        assert_eq!(health.warning(after(182), false, 0), None);
        health.note(false, after(183));
        assert_eq!(health.warning(after(183), false, 0), Some("light"));
    }

    #[test]
    fn pool_health_expires_old_misses_and_restarts_after_a_gap() {
        let mut health = PoolHealth::default();
        let at = |s: u64| 1000 + s;
        health.note(false, at(0));
        health.note(false, at(60));
        assert_eq!(health.warning(at(121), true, 0), None, "the last miss is too old");
        health.note(false, at(3600));
        assert_eq!(health.warning(at(3600), true, 0), None, "one new miss after sleep");
        health.note(false, at(3660));
        assert_eq!(health.warning(at(2000), true, 0), None, "clock set back before both misses");
        health.note(false, at(2059));
        assert_eq!(health.warning(at(2059), true, 0), None);
        health.note(false, at(2060));
        assert_eq!(health.warning(at(2060), true, 0), Some("node"));
    }

    #[test]
    fn pool_health_discards_the_old_reply_even_after_switching_back() {
        let at = 1000;
        let later = at + 60;
        let mut health = PoolHealth::default();
        health.note(false, at);
        health.note(false, later);
        assert_eq!(health.warning(later, true, 0), Some("node"));
        let (old, result) = mpsc::channel();
        health.probe = Some(PoolProbe { result, current: true });
        health.reset();
        health.reset();
        health.collect();
        assert!(health.probe.is_some(), "the old read still occupies the probe slot");
        assert_eq!(
            health.warning(later, true, 0),
            None,
            "the source change clears the warning"
        );
        old.send((false, at)).unwrap();
        health.collect();
        assert!(
            health.misses.is_none(),
            "the old failure cannot count toward the new warning"
        );
    }

    #[test]
    fn pool_health_waits_for_a_failed_move_and_checks_the_backup_after_a_success() {
        let at = 1000;
        let after = |s| at + s;
        let mut health = PoolHealth::default();
        health.note(false, at);
        health.note(false, after(60));
        assert_eq!(health.url("main", Some("backup")), "main");
        assert_eq!(
            health.warning(after(60), true, 1),
            None,
            "the miner's own minute is still running"
        );
        assert_eq!(health.warning(after(60), true, 60), None, "no move has been tried");
        health.backup_attempt = Some(at);
        health.backup_move_failed(at);
        assert_eq!(health.warning(after(65), true, 60), None, "a new miner silence needs a new move");
        health.backup_attempt = Some(after(65));
        assert_eq!(health.warning(after(70), true, 70), None, "the move is still under way");
        health.backup_move_failed(after(65));
        assert_eq!(
            health.warning(after(70), true, 70),
            Some("node"),
            "the failed move counts at once"
        );
        health.note(true, after(142));
        health.backup_attempt = Some(after(142));
        health.backup_move_failed(after(142));
        assert_eq!(
            health.warning(after(142), true, 62),
            None,
            "a failed move with a responsive main pool does not show the bar"
        );

        health.backup_attempt = Some(after(143));
        health.reset();
        health.backup_move_failed(after(143));
        assert_eq!(
            health.warning(after(144), true, 64),
            None,
            "reset discards the old move"
        );
        health.backup_attempt = Some(after(145));
        health.set_backup(true);
        assert_eq!(health.url("main", Some("backup")), "backup");
        assert_eq!(health.warning(after(146), true, 0), None);
        health.note(false, after(150));
        health.note(false, after(209));
        assert_eq!(health.warning(after(209), true, 0), None);
        health.note(false, after(210));
        assert_eq!(health.warning(after(210), true, 0), Some("node"));
        health.set_backup(false);
        assert_eq!(health.url("main", Some("backup")), "main");
        assert_eq!(health.warning(after(210), true, 0), None);
    }

    #[test]
    fn pool_switch_keeps_the_warning_until_a_reply_and_follows_a_successful_move() {
        let dir = std::env::temp_dir().join(format!("goose-pool-switch-health-{}", std::process::id()));
        let b = Backend::open(Config {
            edition: Some(Edition::Mini),
            data: dir.clone(),
            net: "goosecoin-main".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec![],
            pool_url: Some("http://127.0.0.1:9".into()),
            allow_private_peers: false,
        })
        .unwrap();
        b.set_science_port(9);
        assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], true);
        b.light().unwrap().stop(); // Accept mining settings without calling either built-in pool.
        lock(&b.inner).run_pool = Some(MAIN_POOL.into());
        let (old, result) = mpsc::channel();
        let seed_misses = || {
            let mut i = lock(&b.inner);
            i.pool_health.test_time = Some(1060);
            i.pool_health.note(false, 1000);
            i.pool_health.note(false, 1060);
        };
        seed_misses();
        b.pool_switch_tick(true, 59, |_, _| panic!("the miner has not been quiet for a minute"));
        b.pool_switch_tick(true, 0, |_, _| panic!("the miner is hearing from the main pool"));
        assert!(lock(&b.inner).pool_health.misses.is_none(), "recovery before any move restarts the minute");
        seed_misses();
        b.pool_switch_tick(true, 60, |url, _| {
            assert_eq!(url, pool_switch::MAIN_BACKUP_POOL);
            let mut i = lock(&b.inner);
            assert_eq!(i.pool_health.backup_attempt, Some(1060));
            assert_eq!(i.pool_health.warning(1060, false, 60), None, "the move is still pending");
            false
        });
        {
            let mut i = lock(&b.inner);
            assert!(!i.pool_switch.on_backup, "the failed move was undone");
            assert_eq!(i.pool_health.warning(1060, false, 60), Some("light"));
            i.pool_health.probe = Some(PoolProbe { result, current: true });
        }
        b.pool_switch_tick(true, 0, |_, _| panic!("the miner is hearing from the main pool"));
        {
            let mut i = lock(&b.inner);
            assert_eq!(i.pool_health.backup_failed, Some(1060));
            assert_eq!(i.pool_health.warning(1121, false, 0), Some("light"));
            i.mining_on = true;
        }
        b.pool_switch_tick(true, 59, |_, _| panic!("too soon to retry"));
        b.apply_mining(false, None).unwrap();
        {
            let mut i = lock(&b.inner);
            assert!(!i.pool_health.main_was_quiet, "stopping mining ends the quiet observation");
            assert_eq!(i.pool_health.warning(1121, false, 0), Some("light"));
            old.send((true, 1121)).unwrap();
            i.pool_health.test_time = Some(1121);
            i.pool_health.collect();
            assert_eq!(i.pool_health.warning(1121, false, 0), None);
            i.mining_on = true;
        }
        b.pool_switch_tick(true, 60, |url, _| url == pool_switch::MAIN_BACKUP_POOL);
        let i = lock(&b.inner);
        assert_eq!(
            i.pool_health.url(i.pool_url(), Some(pool_switch::MAIN_BACKUP_POOL)),
            pool_switch::MAIN_BACKUP_POOL,
            "health follows the miner after a successful move"
        );
        drop(i);
        super::lock_tests::done(&b, &dir);
    }

    #[test]
    fn pool_health_command_clears_misses_on_recovery_or_source_change() {
        let (b, dir) = super::lock_tests::wallet(Edition::Mini, "pool-health-resets");
        b.set_pool_health_time(1060);
        let health = || b.call("pool.health", &json!({}));
        let warn = |warning: &str| {
            let mut i = lock(&b.inner);
            i.pool_health.note(false, 1000);
            i.pool_health.note(false, 1060);
            i.pool_health.next = Some(1060 + POOL_HEALTH_EVERY);
            i.mining_on = true; // only for the look: no real miner runs here
            drop(i);
            assert_eq!(health()["warning"], warning);
            lock(&b.inner).mining_on = false;
        };
        // read from inside: with mining off the own node's look is always clear
        let forgotten = || {
            let i = lock(&b.inner);
            i.pool_health.misses.is_none() && !i.pool_health.warned
        };
        {
            let mut i = lock(&b.inner);
            i.pool_health.note(false, 1000);
            i.pool_health.note(false, 1060);
            i.pool_health.main_was_quiet = true;
        }
        assert!(health()["warning"].is_null(), "the health call sees quiet end before a failed move");
        warn("light");
        b.switch(true).unwrap();
        assert!(forgotten(), "edition switch");
        warn("node");
        b.apply_mining(false, None).unwrap();
        assert!(forgotten(), "mining stopped");
        {
            let mut i = lock(&b.inner);
            i.pool_health.probe = None;
            i.pool_health.next = None;
            i.pool_health.note(false, 1000);
            i.pool_health.note(false, 1060);
        }
        assert!(health()["warning"].is_null(), "own node, mining off: the pool is not used");
        {
            let mut i = lock(&b.inner);
            assert!(i.pool_health.probe.is_none(), "nor asked");
            assert!(i.pool_health.misses.is_none(), "old misses do not wait for mining");
            i.mining_on = true;
        }
        assert!(health()["warning"].is_null());
        {
            let i = lock(&b.inner);
            assert!(i.pool_health.probe.is_some(), "with mining on it is asked");
            assert_eq!(i.pool_health.next, Some(1060 + POOL_HEALTH_EVERY));
        }
        lock(&b.inner).mining_on = false;
        warn("node");
        assert_eq!(b.call("wallet.lock", &json!({}))["ok"], true);
        assert!(health()["warning"].is_null(), "locked");
        assert_eq!(b.call("wallet.unlock", &json!({}))["ok"], true);
        assert!(forgotten(), "unlocked again");
        warn("node");
        b.set_pool("http://127.0.0.1:10").unwrap();
        assert!(forgotten(), "new pool");
        warn("node");
        lock(&b.inner).settings.proxy = "http://127.0.0.1:9".into();
        assert_eq!(b.call("settings.set", &json!({"proxy": ""}))["ok"], true);
        assert!(forgotten(), "proxy change");
        super::lock_tests::done(&b, &dir);
    }
}

struct Inner {
    /// The schedule's change that last acted or was seen in this run (local minutes, `schedule::began`).
    schedule_run: i64,
    /// Rest stopped mining in this run: it is given back when Rest ends.
    rest_stopped: bool,
    /// A preset's mining start failed (the pool did not answer): tried again from this time (0: nothing to retry).
    schedule_retry: u64,
    keys: Option<Arc<Keys>>,
    /// The text of the key file of the wallet opened in this run, as it was last read or written. It stays when the
    /// wallet locks: with the file gone from the disk, or damaged, it is the last copy of the key
    /// (`Backend::key_text`, `Backend::key_file_state`).
    key_kept: Option<Zeroizing<String>>,
    settings: Settings,
    /// The pool given for this run only. Saved when the run switches to light (`switch_gated`).
    run_pool: Option<String>,
    activity: Activity,
    send_quotes: VecDeque<(String, SendQuote)>,
    foreground_offer: Option<ForegroundOffer>,
    contacts: crate::contacts::Book,
    mining_on: bool,
    /// The wallet locked but its own node did not take the stop: the address it mines to, for `stop_again`.
    stop_owed: Option<goose_rules::hash::Addr>,
    last: Option<(u64, u64)>, // balance and nonce at the last tick
    last_tip: Option<String>, // the block of `last`
    closed_check: bool, // the first whole look after a start has not yet compared with what was saved on disk
    catching_up: bool, // the node had not reached the block of the last look: nothing is measured until it does
    drips: Option<income::Snapshot>, // the account's drips at the same tick: set and kept with `last`
    height: Option<u64>,
    signin_until: u64, // when the pool sign-in the miner holds ends; 0: it may hold none
    pool_name: Option<String>,
    /// The built-in pool's backup (`pool_switch`): mining is on it while the main pool is silent.
    pool_switch: pool_switch::Switch,
    pool_health: PoolHealth,
    resent_at: u64,
}

#[derive(Clone, PartialEq, Eq)]
struct SendQuote {
    sender: [u8; 32],
    to: [u8; 32],
    amount: u64,
    fee: u64,
    review_id: Option<String>,
}

struct ForegroundOffer {
    id: String,
    superseded: bool,
}

impl SendQuote {
    fn new(sender: [u8; 32], to: [u8; 32], amount: u64, fee: u64, args: &Value) -> Self {
        Self { sender, to, amount, fee, review_id: args["review_id"].as_str().map(str::to_owned) }
    }
}

const SEND_QUOTE_MAX: usize = 64;
const REVIEW_SEND_AGAIN: &str = "Review the send again to get a fresh quote.";

impl Inner {
    /// The pool in use: this run's own, or else the saved one. Empty: mining alone.
    fn pool_url(&self) -> &str {
        self.run_pool.as_deref().unwrap_or(&self.settings.pool_url)
    }
}

/// Sends on their way at once: a node keeps at most 16 waiting per sender (07 §4).
pub const ON_ITS_WAY_MAX: usize = 16;
/// `pool.stats` lists this many miners at most (and always this wallet's own line).
pub const POOL_LIST_MAX: usize = 200;
/// `pool.science` hands on this many GPUs at most, each model name at most `POOL_GPU_CHARS` characters.
pub const POOL_SCIENCE_MAX: usize = 100;
pub const POOL_GPU_CHARS: usize = 64;
/// A worker's public Kessler@Home name, as `pool.science` hands it on: at most this many characters.
pub const POOL_NAME_CHARS: usize = 40;
/// `pool.team` hands on this many of the newest daily samples.
pub const POOL_DAYS_MAX: usize = 60;
/// The most teams `pool.team`'s leaderboard holds (the pool lists the top 10, 2 on either side of team 79, and
/// every team above it while it is near the top: 30 at most).
pub const POOL_LADDER_MAX: usize = 30;
/// `pool.stats` hands on this many hourly rows (newest last) and this many recent pool blocks (newest first).
pub const POOL_HOURS_MAX: usize = 25;
pub const POOL_BLOCKS_MAX: usize = 10;
/// A whole number from a pool's answer, no larger than a screen can show exactly; anything else reads 0.
fn count(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0).min((1 << 53) - 1)
}

/// `{day, week, all}` of whole numbers from a pool's answer.
fn three(v: &Value) -> Value {
    json!({"day": count(&v["day"]), "week": count(&v["week"]), "all": count(&v["all"])})
}

/// One miner of the pool's list: its address as goose1 text, `you` for this wallet's own. None when the pool's
/// line has no address that reads.
fn pool_miner(m: &Value, mine: Option<&str>) -> Option<Value> {
    let a: goose_rules::hash::Addr = goose_rules::codec::from_hex(m["addr"].as_str()?).ok()?.try_into().ok()?;
    let address = goose_wallet::addr::encode(&a);
    let part = |v: &Value| v.as_f64().filter(|x| (0.0..=1.0).contains(x)).unwrap_or(0.0);
    Some(json!({"you": mine == Some(address.as_str()), "address": address, "shares": three(&m["shares"]),
        "blocks": three(&m["blocks"]), "uptime": {"day": part(&m["uptime"]["day"]), "week": part(&m["uptime"]["week"])},
        "last_share": count(&m["last_share"]),
        // hashes a second over the last minutes; null when an older pool does not send it
        "hashrate": m["hashrate"].as_f64().filter(|x| x.is_finite() && *x >= 0.0),
        // the part of the next block this miner would get, 0 to 1 (an estimate); null when not sent or out of range
        "cut": m["cut"].as_f64().filter(|x| (0.0..=1.0).contains(x))}))
}

/// A finite, not negative, believable number from a pool's answer (a count of hashes or blocks that may be a fraction).
fn amount(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite() && (0.0..=9.0e15).contains(x))
}

/// A whole number that is really there (not 0 for missing).
fn whole(v: &Value) -> Option<u64> {
    v.as_u64().map(|n| n.min((1 << 53) - 1))
}

/// The pool's hour-by-hour history, newest last: rows with no hour, no span or no work are left out.
fn pool_hours(v: &Value) -> Vec<Value> {
    let rows: Vec<Value> = v
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|h| {
                    let (t, seconds) = (whole(&h["t"]).filter(|t| *t > 0)?, whole(&h["seconds"]).filter(|s| (1..=3600).contains(s))?);
                    Some(json!({"t": t, "seconds": seconds, "work": amount(&h["work"])?, "blocks": count(&h["blocks"]), "expected": amount(&h["expected"]).unwrap_or(0.0)}))
                })
                .collect()
        })
        .unwrap_or_default();
    rows[rows.len().saturating_sub(POOL_HOURS_MAX)..].to_vec()
}

/// The newest blocks of the pool, newest first: a block with no address that reads or no height is left out.
fn pool_blocks(v: &Value, mine: Option<&str>) -> Vec<Value> {
    let one = |b: &Value| {
        let a: goose_rules::hash::Addr = goose_rules::codec::from_hex(b["addr"].as_str()?).ok()?.try_into().ok()?;
        let address = goose_wallet::addr::encode(&a);
        let height = whole(&b["height"]).filter(|h| *h > 0)?;
        Some(json!({"height": height, "time": count(&b["time"]), "you": mine == Some(address.as_str()), "address": address,
            "effort": amount(&b["effort"]).filter(|e| *e <= 1000.0), "reward": whole(&b["reward"])}))
    };
    v.as_array().map(|a| a.iter().filter_map(one).take(POOL_BLOCKS_MAX).collect()).unwrap_or_default()
}

/// What the pool says about the next block, its luck, what it paid today and what its last payout day set aside
/// for the science vault, as numbers only; every part is null (or empty) when an older pool does not send it.
fn pool_extras(p: &Value, mine: Option<&str>) -> Value {
    let luck = &p["luck_24h"];
    let paid = &p["paid_today"];
    let vault = &p["vault"];
    let vault = vault.is_object().then(|| Some(json!({"height": whole(&vault["height"])?, "time": whole(&vault["time"])?, "set_aside": whole(&vault["set_aside"])?}))).flatten();
    // whether the dev wallet takes a share of each reward: false on goosecoin-main; a pool that does not say reads null
    let dev_share = p["dev_share"].as_bool();
    json!({"reward": whole(&p["reward"]), "miners_part": whole(&p["miners_part"]), "dev_share": dev_share, "hours": pool_hours(&p["hours"]),
        "luck_24h": luck.is_object().then(|| json!({"blocks": count(&luck["blocks"]), "expected": amount(&luck["expected"]).unwrap_or(0.0)})),
        "recent_blocks": pool_blocks(&p["recent_blocks"], mine),
        "paid_today": paid.is_object().then(|| json!({"blocks": count(&paid["blocks"]), "miners": count(&paid["miners"])})),
        "vault": vault})
}

/// The body of a ready `GET /pool/science`: at most `POOL_SCIENCE_MAX` GPUs, the fastest first, objects only.
fn pool_science_page(o: &Value) -> Value {
    let mut ws: Vec<Value> = o["workers"].as_array().map(|a| a.iter().filter(|w| w.is_object()).map(pool_worker).collect()).unwrap_or_default();
    // a day later than the pool's own clock (plus a day) is not a day it saw: it reads unknown
    let latest = count(&o["time"]).max(count(&o["updated"]));
    if latest > 0 {
        for w in &mut ws {
            for k in ["first_seen", "last_seen"] {
                if w[k].as_u64().is_some_and(|t| t > latest.saturating_add(86_400)) {
                    w[k] = Value::Null;
                }
            }
        }
    }
    ws.sort_by(|a, b| b["credit_hour"].as_f64().unwrap_or(0.0).total_cmp(&a["credit_hour"].as_f64().unwrap_or(0.0)));
    ws.truncate(POOL_SCIENCE_MAX);
    json!({"ready": true, "team": crate::kessler::TEAM, "time": count(&o["time"]), "updated": count(&o["updated"]),
        "count": count(&o["count"]).max(ws.len() as u64), "workers": ws})
}

/// A worker's public Kessler@Home name from the pool (PR #92): plain text, never an identity. Control, format and
/// invisible characters (bidi overrides, zero-width spaces, tag characters) go, any run of spacing becomes one space,
/// and it is cut to `POOL_NAME_CHARS`; nothing left reads null. The pool already took the `[goose:...]` link code out.
fn pool_worker_name(v: &Value) -> Option<String> {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c as u32, 0xAD | 0x34F | 0x61C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F | 0x202A..=0x202E
                | 0x2060..=0x206F | 0x2800 | 0x3164 | 0xE000..=0xF8FF | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFF | 0x1D173..=0x1D17A
                | 0xE0000..=0xE0FFF | 0xF0000..=0x10FFFF)
    };
    // combining marks: two at most on one letter, so a stack of them cannot grow over the rows around it
    let mark = |c: char| matches!(c as u32, 0x300..=0x36F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F);
    let mut marks = 0;
    let mut out = String::new();
    for c in v.as_str()?.chars().take(400) {
        if c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else if mark(c) {
            marks += 1;
            if marks <= 2 && !out.is_empty() && !out.ends_with(' ') {
                out.push(c);
            }
            continue;
        } else if !hidden(c) {
            out.push(c);
        }
        marks = 0;
    }
    let name: String = out.trim().chars().take(POOL_NAME_CHARS).collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.to_string())
}

/// One science GPU of the pool's list: numbers, a bounded model name and a bounded public name, nothing else the pool says.
fn pool_worker(w: &Value) -> Value {
    // a model name is plain text from a short allowlist (the same as the pool's), cut short; anything else reads null
    let gpu: String = w["gpu"].as_str().unwrap_or("").chars().take(POOL_GPU_CHARS).collect();
    let gpu = gpu.trim();
    let gpu = if gpu.chars().all(|c| c.is_ascii_alphanumeric() || " ._()+-/".contains(c)) { gpu } else { "" };
    let speed = w["credit_hour"].as_f64().filter(|x| x.is_finite() && *x >= 0.0).map_or(0.0, |x| (x.min(1e12) * 10.0).round() / 10.0);
    // 0 is "no time": unknown, never 1 January 1970
    let day = |k: &str| w[k].as_u64().filter(|t| *t > 0).map(|_| count(&w[k]));
    json!({"name": pool_worker_name(&w["name"]), "gpu": (!gpu.is_empty()).then_some(gpu), "credit": count(&w["credit"]), "credit_hour": speed,
        "last_seen": day("last_seen"), "first_seen": day("first_seen")})
}

#[cfg(test)]
mod pool_science_tests {
    use super::{pool_science_page, pool_worker, POOL_GPU_CHARS, POOL_NAME_CHARS, POOL_SCIENCE_MAX};
    use serde_json::json;

    #[test]
    fn a_science_gpu_is_numbers_and_a_short_name() {
        let w = pool_worker(&json!({"gpu": "NVIDIA GeForce RTX 4070", "credit": 5120, "credit_hour": 812.349, "last_seen": 1796000000, "id": 7, "name": "x", "cpid": "ab"}));
        assert_eq!(w, json!({"name": "x", "gpu": "NVIDIA GeForce RTX 4070", "credit": 5120, "credit_hour": 812.3, "last_seen": 1796000000, "first_seen": null}));
        let long = pool_worker(&json!({"gpu": format!("A B{}", "x".repeat(500)), "credit": -1, "credit_hour": -3, "last_seen": null}));
        assert_eq!(long["gpu"].as_str().unwrap().chars().count(), POOL_GPU_CHARS);
        assert!(long["gpu"].as_str().unwrap().starts_with("A Bx"));
        assert_eq!((long["credit"].clone(), long["credit_hour"].clone(), long["last_seen"].clone()), (json!(0), json!(0.0), json!(null)));
        // the pool sends 0 when it has no time for a GPU: that reads unknown, not 1 January 1970
        assert!(pool_worker(&json!({"gpu": "x", "last_seen": 0}))["last_seen"].is_null());
        assert!(pool_worker(&json!({"gpu": "x", "first_seen": 0}))["first_seen"].is_null());
        assert_eq!(pool_worker(&json!({"first_seen": 1795996800u64}))["first_seen"], json!(1795996800u64));
        for bad in [json!(-5), json!("1795996800"), json!(1.5)] {
            assert!(pool_worker(&json!({"first_seen": bad}))["first_seen"].is_null(), "{bad}");
        }
        for bad in [json!({"gpu": null}), json!({"gpu": "  "}), json!({"gpu": 5})] {
            assert!(pool_worker(&bad)["gpu"].is_null(), "{bad}");
        }
        // only A-Za-z0-9 and " ._()+-/" pass: a bidi override, a zero-width space, accents, a newline read null
        for bad in ["RTX\u{202e}4070", "RTX\u{200b}4070", "Radeon RX 7900 XTX\u{e9}", "caf\u{e9}", "A\nB", "<b>x</b>"] {
            assert!(pool_worker(&json!({"gpu": bad}))["gpu"].is_null(), "{bad:?}");
        }
        assert_eq!(pool_worker(&json!({"gpu": "AMD Radeon RX 7900 XTX (gfx1100)/x+y_z-1.0"}))["gpu"], "AMD Radeon RX 7900 XTX (gfx1100)/x+y_z-1.0");
    }

    #[test]
    fn a_worker_name_is_short_plain_text() {
        let n = |v: serde_json::Value| pool_worker(&json!({"name": v}))["name"].clone();
        assert_eq!(n(json!("Goose Fan")), json!("Goose Fan"));
        // names are any language: letters of every script pass, as text (the screens escape it)
        assert_eq!(n(json!("Ganso Ñandú 鹅")), json!("Ganso Ñandú 鹅"));
        assert_eq!(n(json!("<img src=x onerror=alert(1)>")), json!("<img src=x onerror=alert(1)>"), "kept as text: the screens escape it");
        // bidi overrides, zero-width and tag characters, controls and soft hyphens go; spacing becomes one space
        assert_eq!(n(json!("ab\u{202e}cd\u{200b}e\u{2066}f\u{e0041}g\u{ad}h\u{0}i\u{feff}j")), json!("abcdefghij"));
        assert_eq!(n(json!("  a \t\n  b\u{2028}c\u{3000} ")), json!("a b c"));
        let long = n(json!(format!("{} tail", "x".repeat(500))));
        assert_eq!(long.as_str().unwrap().chars().count(), POOL_NAME_CHARS);
        let multi = n(json!("é".repeat(100)));
        assert_eq!(multi.as_str().unwrap().chars().count(), POOL_NAME_CHARS, "counted in characters, not bytes");
        assert_eq!(n(json!(format!("{}  b", "a".repeat(POOL_NAME_CHARS - 1)))), json!("a".repeat(POOL_NAME_CHARS - 1)), "no space left at the cut");
        for bad in [json!(null), json!(""), json!("   "), json!("\u{200b}\u{202e}"), json!(5), json!(["a"]), json!({"a": 1})] {
            assert!(n(bad.clone()).is_null(), "{bad}");
        }
        assert!(pool_worker(&json!({"gpu": "x"}))["name"].is_null(), "an older pool sends no names");
        // blank-looking braille, private-use and specials go; marks stay at two a letter
        assert!(n(json!("\u{2800}\u{2800}")).is_null());
        assert_eq!(n(json!("a\u{e000}b\u{fffc}c\u{f0000}d")), json!("abcd"));
        assert_eq!(n(json!(format!("e{}x", "\u{301}".repeat(30)))), json!("e\u{301}\u{301}x"));
        assert!(n(json!("\u{301}\u{301}")).is_null(), "a mark with no letter goes");
    }

    #[test]
    fn a_ready_science_page_is_cut_sorted_and_bounded() {
        let mut ws: Vec<_> = (0..150).map(|i| json!({"gpu": format!("G{i}"), "credit_hour": i})).collect();
        ws.insert(3, json!("junk"));
        ws.push(json!(null));
        let p = pool_science_page(&json!({"ready": true, "time": 1796000100, "updated": 1796000200, "count": 7, "workers": ws}));
        let list = p["workers"].as_array().unwrap();
        assert_eq!(list.len(), POOL_SCIENCE_MAX);
        assert_eq!((list[0]["gpu"].clone(), list[99]["gpu"].clone()), (json!("G149"), json!("G50")));
        assert_eq!((p["ready"].clone(), p["time"].clone(), p["updated"].clone()), (json!(true), json!(1796000100u64), json!(1796000200u64)));
        assert_eq!(p["count"], json!(100), "count is never less than the list");
        let big = pool_science_page(&json!({"ready": true, "count": 4000, "workers": [{"credit_hour": 1}]}));
        assert_eq!((big["count"].clone(), big["workers"].as_array().unwrap().len()), (json!(4000), 1));
        // a day after the pool's own clock reads unknown; within a day it stays
        let t = 1_796_000_000u64;
        let p = pool_science_page(&json!({"ready": true, "time": t, "workers": [{"first_seen": u64::MAX >> 11, "last_seen": t + 86_400}, {"first_seen": t + 86_401}]}));
        let l = p["workers"].as_array().unwrap();
        assert!(l[0]["first_seen"].is_null() && l[1]["first_seen"].is_null());
        assert_eq!(l[0]["last_seen"], json!(t + 86_400));
        let none = pool_science_page(&json!({"ready": true, "workers": "nope"}));
        assert_eq!((none["workers"].clone(), none["count"].clone()), (json!([]), json!(0)));
    }
}

#[cfg(test)]
mod pool_miner_tests {
    use super::pool_miner;
    use serde_json::json;

    #[test]
    fn a_miners_speed_passes_through_or_is_null() {
        let addr = "00".repeat(std::mem::size_of::<goose_rules::hash::Addr>());
        let with = pool_miner(&json!({"addr": addr, "hashrate": 1234.5}), None).unwrap();
        assert_eq!(with["hashrate"], json!(1234.5));
        for bad in [json!({"addr": addr}), json!({"addr": addr, "hashrate": null}), json!({"addr": addr, "hashrate": "fast"}), json!({"addr": addr, "hashrate": -1})] {
            assert!(pool_miner(&bad, None).unwrap()["hashrate"].is_null(), "{bad}");
        }
    }

    fn addr() -> String {
        "00".repeat(std::mem::size_of::<goose_rules::hash::Addr>())
    }

    #[test]
    fn a_miners_cut_is_a_fraction_or_null() {
        let a = addr();
        assert_eq!(pool_miner(&json!({"addr": a, "cut": 0.25}), None).unwrap()["cut"], json!(0.25));
        for bad in [json!({"addr": a}), json!({"addr": a, "cut": null}), json!({"addr": a, "cut": "half"}), json!({"addr": a, "cut": -0.1}), json!({"addr": a, "cut": 1.5})] {
            assert!(pool_miner(&bad, None).unwrap()["cut"].is_null(), "{bad}");
        }
    }

    #[test]
    fn the_pools_history_passes_through_as_numbers() {
        let a = addr();
        let hours: Vec<_> = (0..30).map(|i| json!({"t": 1_700_000_000u64 + i * 3600, "seconds": 3600, "work": 5.0e6, "blocks": 1, "expected": 0.5})).collect();
        let blocks: Vec<_> = (1..=12).map(|h| json!({"height": h, "time": 1_700_000_000u64, "addr": a, "effort": 0.8, "reward": 220_000_000u64})).collect();
        let o = json!({"reward": 220_000_000u64, "miners_part": 43_560_000u64, "hours": hours, "luck_24h": {"blocks": 3, "expected": 2.5},
            "recent_blocks": blocks, "paid_today": {"blocks": 2, "miners": 87_120_000u64},
            "vault": {"height": 48_120, "time": 1_700_000_000u64, "set_aside": 53_400_000u64}});
        let me = goose_wallet::addr::encode(&goose_rules::codec::from_hex(&a).unwrap().try_into().unwrap());
        let r = super::pool_extras(&o, Some(me.as_str()));
        assert_eq!((r["reward"].clone(), r["miners_part"].clone()), (json!(220_000_000u64), json!(43_560_000u64)));
        assert_eq!(r["hours"].as_array().unwrap().len(), 25);
        assert_eq!(r["hours"][24]["t"], json!(1_700_000_000u64 + 29 * 3600), "the newest 25 stay, newest last");
        assert_eq!(r["luck_24h"], json!({"blocks": 3, "expected": 2.5}));
        assert_eq!(r["recent_blocks"].as_array().unwrap().len(), 10);
        assert_eq!(r["recent_blocks"][0]["height"], json!(1));
        assert_eq!(r["recent_blocks"][0]["you"], json!(true));
        assert!(r["recent_blocks"][0]["address"].as_str().unwrap().starts_with("goose1"));
        assert_eq!(r["paid_today"], json!({"blocks": 2, "miners": 87_120_000u64}));
        assert_eq!(r["vault"], json!({"height": 48_120, "time": 1_700_000_000u64, "set_aside": 53_400_000u64}));
        let none = super::pool_extras(&json!({"vault": {"height": 5, "time": 6, "set_aside": 0}}), None);
        assert_eq!(none["vault"]["set_aside"], json!(0), "nothing set aside is a real 0, not missing");
    }

    #[test]
    fn an_older_pool_gives_nulls_and_empty_lists() {
        let r = super::pool_extras(&json!({"hashrate": 5}), None);
        assert!(r["reward"].is_null() && r["miners_part"].is_null() && r["luck_24h"].is_null() && r["paid_today"].is_null() && r["vault"].is_null());
        assert_eq!((r["hours"].clone(), r["recent_blocks"].clone()), (json!([]), json!([])));
    }

    #[test]
    fn hostile_history_is_dropped_never_passed_on() {
        let a = addr();
        let o = json!({"reward": "lots", "miners_part": -5, "luck_24h": "<b>luck</b>", "paid_today": [1], "vault": {"height": "x", "time": 5, "set_aside": 1},
            "hours": [{"t": "now", "seconds": 3600, "work": 1.0}, {"t": 5, "seconds": 0, "work": 1.0}, {"t": 5, "seconds": 99999, "work": 1.0},
                      {"t": 5, "seconds": 60, "work": -1.0}, {"t": 5, "seconds": 60, "work": 1.0e300}, "x", null,
                      {"t": 5, "seconds": 60, "work": 7.0, "blocks": "many", "expected": "<i>"}],
            "recent_blocks": [{"height": 1, "addr": "<script>", "effort": 1.0}, {"height": 0, "addr": a}, {"addr": a}, 7,
                              {"height": 9, "time": "x", "addr": a, "effort": -3, "reward": 1.5}]});
        let r = super::pool_extras(&o, None);
        assert!(r["reward"].is_null() && r["miners_part"].is_null() && r["luck_24h"].is_null() && r["paid_today"].is_null() && r["vault"].is_null());
        for bad in [json!("<b>v</b>"), json!([1]), json!({"height": 1, "time": 2, "set_aside": -4}), json!({"height": 1, "time": 2, "set_aside": "<i>"}), json!({"height": 1, "time": 2}), json!({"height": 1, "set_aside": 5}), json!({"height": 1, "time": 2, "set_aside": 1.5})] {
            assert!(super::pool_extras(&json!({"vault": bad}), None)["vault"].is_null());
        }
        assert_eq!(r["hours"], json!([{"t": 5, "seconds": 60, "work": 7.0, "blocks": 0, "expected": 0.0}]));
        assert_eq!(r["recent_blocks"].as_array().unwrap().len(), 1);
        let b = &r["recent_blocks"][0];
        assert_eq!((b["height"].clone(), b["time"].clone(), b["effort"].clone(), b["reward"].clone()), (json!(9), json!(0), json!(null), json!(null)));
        assert!(!r.to_string().contains('<'));
    }
}

/// Why a send to the wallet's own address is not quoted or sent.
const OWN_ADDRESS: &str = "that is this wallet's own address: you cannot send GOOSE to yourself";
/// A fee over this many times the smallest fee needs `fee_high_ok` (a typo guard).
pub const FEE_HIGH_TIMES: u64 = 100;
/// A send on its way is offered again this often, in case a node lost it.
pub const RESEND_SECONDS: u64 = 60;
/// An account nonce above this is no real account's: the answer is refused.
pub const NONCE_BELIEVABLE: u64 = 1 << 48;

/// What a restart into an update leaves in the data folder for the next start: when, and whether mining and
/// science were on (crate::update). Read once and removed at the next start.
pub const RESTART_FILE: &str = "restart.json";
/// A restart note older than this is not from the restart that just happened: the start ignores it, and
/// science stays stopped as after any quit.
pub const RESTART_FRESH_SECONDS: u64 = 600;

/// Whether a wallet whose update is in place may restart into it now: never while a send is on its way or
/// being made, and never when it would lock an open password wallet (mining stops until the password is typed).
pub fn restart_ok(installed: bool, sending: bool, would_lock: bool) -> bool {
    installed && !sending && !would_lock
}

/// The restart note at the next start, then removed: `(mining, science)`, or None when there is none or it
/// is not fresh.
fn take_restart_note(data: &std::path::Path) -> Option<(bool, bool)> {
    let f = data.join(RESTART_FILE);
    let bytes = std::fs::read(&f).ok()?;
    let _ = std::fs::remove_file(&f);
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let t = v["time"].as_u64()?;
    let n = now();
    if t > n || n - t > RESTART_FRESH_SECONDS {
        return None;
    }
    Some((v["mining"].as_bool() == Some(true), v["science"].as_bool() == Some(true)))
}

type R = Result<Value, String>;

/// A lock that a panicked thread left behind is still usable: the wallet keeps answering (each
/// guarded value is whole after every step that writes it).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A built-in goose pool answers its own page with the name both built-in pools sign in for.
fn pool_answers(url: &str, p: &Params) -> bool {
    NodeClient::new(url, p)
        .and_then(|c| c.call("GET", "/pool/info", None))
        .is_ok_and(|r| r.get("name").and_then(Value::as_str) == Some(pool_switch::MAIN_POOL_NAME))
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn max_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .saturating_sub(1)
        .max(1)
}

/// A number the node gives as a decimal string (or a number).
fn height_of(st: &serde_json::Map<String, Value>) -> Option<u64> {
    let h = match st.get("height")? {
        Value::String(s) => s.parse().ok(),
        v => v.as_u64(),
    };
    // a height no chain reaches is an answer not to trust
    h.filter(|h| tracker::believable(*h))
}

/// A word from a node or pool (a refusal code), kept to a short plain word: it is shown on a screen.
/// "burn" or "pool" for the two reserved addresses the chain takes sends to; None for any other address.
fn reserved_name(a: &goose_rules::hash::Addr) -> Option<&'static str> {
    if *a == goose_rules::hash::BURN {
        Some("burn")
    } else if *a == goose_rules::hash::POOL {
        Some("pool")
    } else {
        None
    }
}

fn reserved_warning(name: &str) -> &'static str {
    match name {
        "burn" => "This is the burn address: GOOSE sent there is gone for good.",
        _ => "This is the goose pool's own account: GOOSE sent there is paid out to the pool's members, not to a person you name.",
    }
}

fn node_word(v: Option<&Value>) -> String {
    v.and_then(Value::as_str)
        .unwrap_or("?")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(32)
        .collect()
}

enum SendReply<'a> {
    Accepted,
    Refused(&'a str),
    Unclear,
}

fn send_reply<'a>(reply: &'a serde_json::Map<String, Value>, id: &str) -> SendReply<'a> {
    if reply.get("id").is_some_and(|echo| {
        !echo.is_null() && !echo.as_str().is_some_and(|echo| echo.eq_ignore_ascii_case(id))
    }) {
        return SendReply::Unclear;
    }
    match reply.get("status").and_then(Value::as_str) {
        Some("rejected") => reply
            .get("code")
            .and_then(Value::as_str)
            .filter(|&code| tracker::definitive_send_refusal(code) || matches!(code, "E_TX_NONCE" | "E_TX_FUNDS"))
            .map_or(SendReply::Unclear, SendReply::Refused),
        Some("accepted" | "known") if reply.get("ok") == Some(&Value::Bool(true)) => SendReply::Accepted,
        _ => SendReply::Unclear,
    }
}

/// A node's refusal code in words for the person (the screens have the same words for a send refused later:
/// `WHY` in ui/app.js). A code with no words here is shown as it is.
fn refusal_words(code: &str) -> String {
    match code {
        "E_TX_FUNDS" => "not enough GOOSE for the amount and the fee",
        "E_TX_AMOUNT" => "the amount must be more than zero",
        "E_TX_FEE" => "the fee is below the smallest fee",
        "E_TX_ADDR" => "the chain does not take a send to this address",
        "E_TX_NONCE" => "its number does not fit: another send used it, or an earlier one has not landed",
        "E_TX_KEY" | "E_TX_SIG" => "the node did not accept its signature",
        "" | "?" => "the node did not say why",
        c => return format!("the node refused it ({c})"),
    }
    .to_string()
}

/// What these sends (`Backend::open_sends`) will still take from a balance. `nonce` is the account's, read
/// with that balance: a send with a lower number is paid for in it already, whatever its line says.
fn unpaid(sends: &[(u64, u64)], nonce: u64) -> u64 {
    sends.iter().filter(|(n, _)| *n >= nonce).fold(0u64, |sum, (_, cost)| sum.saturating_add(*cost))
}

/// `wallet.send` through a node that does not have this wallet's last sends yet.
const NODE_CATCHING_UP: &str = "the node is still catching up with the chain and does not have your last sends yet. \
     Nothing was sent: try again when it has caught up";

/// The number of a wallet's next send: after its open sends (`Backend::open_sends`) and the account's own number.
fn next_nonce(sends: &[(u64, u64)], nonce: u64) -> u64 {
    sends.iter().filter_map(|(n, _)| n.checked_add(1)).max().unwrap_or(0).max(nonce)
}

/// `wallet.send` beside a refused send that may land (`Backend::refused_may_land`).
const MAYBE_PAID: &str = "The node refused an earlier send, but it may have arrived after all, or may still arrive. \
     Check with the person you paid, or on another node, before you send again.";

/// The tip block's time (seconds), from /api/status.
fn tip_time(st: &serde_json::Map<String, Value>) -> Option<u64> {
    match st.get("time")? {
        Value::String(s) => s.parse().ok(),
        v => v.as_u64(),
    }
}

/// A count the node gives as a decimal string or a number (0 when it gives none).
fn num_text(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::String(c)) => c.parse().unwrap_or(0),
        Some(v) => v.as_u64().unwrap_or(0),
        None => 0,
    }
}

/// The heights of a `/api/history` answer: whole numbers under `before`, each below the one before it, none the first
/// block's (it holds no sends). None when they are anything else.
fn heights_under(v: Option<&Value>, before: Option<u64>) -> Option<Vec<u64>> {
    let mut under = before.unwrap_or(u64::MAX);
    let mut out = vec![];
    for x in v?.as_array()? {
        let h = x.as_str()?.parse().ok().filter(|h| (1..under).contains(h))?;
        under = h;
        out.push(h);
    }
    Some(out)
}

/// The 32 bytes of a `goose1...` address. That form only: the hex form has no checksum, so a typo in it would be
/// another address.
pub(crate) fn goose1(text: &str) -> Result<goose_rules::hash::Addr, String> {
    let text = text.trim();
    if !text.to_ascii_lowercase().starts_with("goose1") {
        return Err("a GOOSE address starts with goose1".into());
    }
    addr::decode(text).ok_or_else(|| {
        if text.starts_with("goose1") {
            "this address has a typo: check it letter by letter".to_string()
        } else {
            "a GOOSE address starts with goose1".to_string()
        }
    })
}

/// A block or send id as the screens give it: 64 hex digits (lower case after this).
fn hex_id(v: &Value) -> Result<String, String> {
    let s = v.as_str().ok_or("an id is 64 letters and digits")?.trim().to_ascii_lowercase();
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(s)
    } else {
        Err("an id is 64 letters and digits (0 to 9, a to f)".into())
    }
}

fn arg_str<'a>(a: &'a Value, k: &str) -> Result<&'a str, String> {
    a.get(k).and_then(Value::as_str).ok_or(format!("{k} is missing"))
}

/// Where a key file copy may go, best first: the person's Documents folder, then their home folder
/// (%USERPROFILE% on Windows, $HOME elsewhere).
fn copy_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    pick_copy_dirs(crate::documents_dir(), home)
}

/// `documents` is the folder the system itself names: on Windows it can be in OneDrive or on another drive, and
/// an old `Documents` often stays behind in the home folder. That old one is never used: nobody looks there.
fn pick_copy_dirs(documents: Option<PathBuf>, home: Option<PathBuf>) -> Vec<PathBuf> {
    documents.filter(|d| d.is_dir()).into_iter().chain(home).collect()
}

/// Writes a key file copy under a free name in `dir` and reads it back: a path is returned only for a file that
/// is there and is the same, byte for byte.
fn save_copy(dir: &std::path::Path, tag: &str, text: &str) -> Result<PathBuf, String> {
    for n in 1..100 {
        let name = if n == 1 { format!("goose3-key-copy-{tag}.key") } else { format!("goose3-key-copy-{tag}-{n}.key") };
        let p = dir.join(name);
        if p.exists() || keyfile::side_file(&p).exists() {
            continue;
        }
        keyfile::write_new(&p, text)?;
        return read_back(&p, text).map(|_| p);
    }
    Err("there are 99 copies in that folder already: move some away".into())
}

/// The copy just written at `p` must hold `text`. One that does not is removed: a bad copy left behind would pass
/// for a good one later.
fn read_back(p: &std::path::Path, text: &str) -> Result<(), String> {
    if std::fs::read(p).map(Zeroizing::new).is_ok_and(|b| b.as_slice() == text.as_bytes()) {
        return Ok(());
    }
    let _ = std::fs::remove_file(p);
    Err("the copy did not read back as it was written: do not rely on it, save it again".into())
}

#[cfg(test)]
mod copy_dirs_tests {
    use super::{pick_copy_dirs, read_back, save_copy};

    #[test]
    fn a_key_file_copy_goes_to_the_documents_folder_the_system_names() {
        let root = std::env::temp_dir().join(format!("goose-copy-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (home, moved) = (root.join("home"), root.join("OneDrive").join("Documents"));
        let old = home.join("Documents");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(pick_copy_dirs(Some(old.clone()), Some(home.clone())), vec![old, home.clone()]);
        // moved to a drive that is not there now, or not named at all: the home folder, never the old Documents
        assert_eq!(pick_copy_dirs(Some(moved.clone()), Some(home.clone())), vec![home.clone()]);
        assert_eq!(pick_copy_dirs(None, Some(home.clone())), vec![home.clone()]);
        // moved, with the old folder left behind: never the old one
        std::fs::create_dir_all(&moved).unwrap();
        assert_eq!(pick_copy_dirs(Some(moved.clone()), Some(home.clone())), vec![moved.clone(), home.clone()]);
        assert_eq!(pick_copy_dirs(Some(moved.clone()), None), vec![moved]);
        assert!(pick_copy_dirs(None, None).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_that_reads_back_wrong_is_an_error_and_does_not_stay() {
        let dir = std::env::temp_dir().join(format!("goose-read-back-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = save_copy(&dir, "abcdefgh", "sealed").unwrap();
        assert!(read_back(&p, "sealed").is_ok() && p.is_file());
        std::fs::write(&p, "seal").unwrap();
        assert!(read_back(&p, "sealed").unwrap_err().contains("did not read back"));
        assert!(!p.exists());
        assert!(read_back(&p, "sealed").is_err(), "a copy that is gone is not saved");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_names_a_documents_folder_that_is_there() {
        let d = crate::documents_dir().expect("Windows names a Documents folder");
        assert!(d.is_absolute() && d.is_dir(), "{}", d.display());
    }
}

/// A password or passphrase argument: text (not empty), or null for none.
fn secret_arg(a: &Value, k: &str, what: &str) -> Result<Option<Zeroizing<String>>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => {
            Err(format!("an empty {what} is no {what}: type one, or choose none"))
        }
        Some(Value::String(s)) => Ok(Some(Zeroizing::new(s.clone()))),
        _ => Err(format!("the {what} is text")),
    }
}

/// The shortest password the wallet accepts when one is set: create, restore, recover and change. Opening a
/// wallet whose older, shorter password is already set still works (`secret_arg`), so nobody is locked out.
pub const PASSWORD_MIN: usize = 10;

/// A NEW password: `secret_arg`, and at least `PASSWORD_MIN` characters. A sealed key file copy is only as strong as
/// this password (it can sit in a synced Documents folder), so the floor is here in the backend, not only on screen.
fn new_password_arg(a: &Value, k: &str, what: &str) -> Result<Option<Zeroizing<String>>, String> {
    let pw = secret_arg(a, k, what)?;
    if let Some(p) = &pw {
        if p.chars().count() < PASSWORD_MIN {
            return Err(format!(
                "a {what} needs at least {PASSWORD_MIN} characters: a short one is easy to guess, and a copy of the key file can end up in a synced folder"
            ));
        }
    }
    Ok(pw)
}

/// Makes the wallet's data folder if it is not there. Owner only, on a folder the wallet made: a folder the person
/// named (--data) that was there before keeps its own permissions (the key file in it is owner-only either way).
pub fn make_data_dir(data: &std::path::Path) -> Result<(), String> {
    let made = !data.exists();
    std::fs::create_dir_all(data).map_err(|e| format!("cannot make the data folder: {e}"))?;
    #[cfg(unix)]
    if made {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(data, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = made;
    Ok(())
}

fn pool_url_ok(cfg: &Config, url: &str) -> Result<(), String> {
    if url.starts_with("https://") || cfg.allow_private_peers {
        return Ok(());
    }
    let host = url
        .strip_prefix("http://")
        .and_then(|r| r.split('/').next())
        .map(|h| h.rsplit_once(':').map_or(h, |(a, _)| a).trim_matches(['[', ']']))
        .unwrap_or("");
    let local = host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if local {
        Ok(())
    } else {
        Err("the pool's address must start with https://".into())
    }
}

fn pool_text_ok(cfg: &Config, url: &str) -> Result<(), String> {
    if !url.is_empty() {
        if goose_node::net::wire::peer_address(url).is_none() {
            return Err("a goose pool's address looks like https://pool.example.org (no path, no user name, lowercase)".into());
        }
        pool_url_ok(cfg, url)?;
    }
    Ok(())
}

impl Backend {
    pub fn open(cfg: Config) -> Result<Arc<Backend>, String> {
        Self::open_with_faucet(cfg, true, None)
    }

    /// For `--check`: the wallet as `open` makes it, but no setting is written (`settings.json` stays as it is,
    /// also when the flags given differ from it).
    pub fn open_to_look(cfg: Config) -> Result<Arc<Backend>, String> {
        Self::open_with_faucet(cfg, false, None)
    }

    fn default_updater(data: &std::path::Path, count_start: bool) -> Arc<crate::update::Updater> {
        crate::update::Updater::with_launch(
            data.to_path_buf(),
            crate::update::Sources::official(),
            std::env::current_exe().ok(),
            VERSION,
            crate::update::enabled(),
            count_start,
        )
    }

    #[cfg(test)]
    pub(crate) fn open_with_faucet_test_payments(
        cfg: Config,
        save: bool,
        faucet_override: Option<crate::faucet::DevOverride>,
    ) -> Result<Arc<Backend>, String> {
        Self::open_from_with_faucet(cfg, save, Self::default_updater, faucet_override, None, true, Platform::current())
    }

    pub fn open_with_faucet(
        cfg: Config,
        save: bool,
        faucet_override: Option<crate::faucet::DevOverride>,
    ) -> Result<Arc<Backend>, String> {
        Self::open_with_run_pool(cfg, save, faucet_override, None)
    }

    /// Opens with the pool from `--pool`. A saving start in light mode makes it the saved choice.
    pub fn open_with_run_pool(
        cfg: Config,
        save: bool,
        faucet_override: Option<crate::faucet::DevOverride>,
        run_pool: Option<String>,
    ) -> Result<Arc<Backend>, String> {
        Self::open_from_with_faucet(cfg, save, Self::default_updater, faucet_override, run_pool, false, Platform::current())
    }

    /// `updater` makes the updater on the data folder, and is told whether this start counts (a test brings its
    /// own: a test build has updates off).
    fn open_from_with_faucet(
        cfg: Config,
        save: bool,
        updater: impl FnOnce(&std::path::Path, bool) -> Arc<crate::update::Updater>,
        faucet_override: Option<crate::faucet::DevOverride>,
        mut run_pool: Option<String>,
        test_http_payments: bool,
        platform: Platform,
    ) -> Result<Arc<Backend>, String> {
        let science_availability = platform.science_availability();
        make_data_dir(&cfg.data)?;
        // a light start saves the pool from --pool, so a typo is refused here: before the settings change, and before
        // the start is counted (it says nothing about an update)
        if let Some(u) = &run_pool {
            if cfg.edition.map_or_else(|| !Settings::load(&cfg.data).own_node, |ed| ed == Edition::Mini) {
                pool_text_ok(&cfg, u).map_err(|e| {
                    format!("the pool given with --pool cannot be used: {e}. The saved pool stays as it was.")
                })?;
            }
        }
        // first of all, so that a start is counted before anything below can fail: an update that cannot open the
        // wallet is then put back after its tries. A look (--check) is no start of the program: it counts nothing
        let update = updater(&cfg.data, save);
        let p = Arc::new(goose_wallet::params_for(&cfg.net, &cfg.test_params, cfg.genesis_time)?);
        #[cfg_attr(not(test), allow(unused_mut))]
        let mut faucet = crate::faucet::Faucet::new(
            cfg.data.clone(),
            cfg.net.clone(),
            &p,
            &cfg.test_params,
            cfg.genesis_time,
            faucet_override.as_ref(),
        )?;
        #[cfg(test)]
        if test_http_payments {
            faucet.enable_test_http_payments();
        }
        #[cfg(not(test))]
        let _ = test_http_payments;
        let mut settings = Settings::load(&cfg.data);
        if science_availability.disabled_reason().is_some() {
            settings.gpu_on = false;
            settings.paused_until = 0;
        }
        // The last run on this folder ended without a quit (a crash, a kill, a power cut): this start turns nothing
        // on by itself (#158). Mining waits for the person (`Settings::mining_waits`, saved below with the rest), and
        // science reads "off" as after a quit (below). A look (--check) is no start: it reads the mark and changes
        // nothing. Mining does not wait where the person's own switch says to go on with nobody there (`open_alone`),
        // unless the last run did just that and ended soon after: mining itself may be what crashes the wallet.
        let after_crash = save && settings.running;
        if after_crash && (!settings.open_alone || settings.on_trial) {
            settings.mining_waits = true;
        }
        if let Some(ed) = cfg.edition {
            settings.own_node = ed == Edition::Full;
        }
        let edition = if settings.own_node {
            Edition::Full
        } else {
            Edition::Mini
        };
        let saved_pool = if edition == Edition::Mini {
            run_pool.take()
        } else {
            None
        };
        if let Some(u) = saved_pool.or_else(|| cfg.pool_url.clone()) {
            settings.pool_url = u;
            settings.solo = false;
        }
        // the settings could not be read: the window opens all the same, on the network's own pool, so that the person
        // can look at them. Until then nothing goes out and nothing is saved (`Settings::unread`)
        let unread = settings.unread.is_some();
        if unread && settings.pool_url.is_empty() {
            settings.pool_url = default_pool(&cfg.net).unwrap_or_default().to_string();
        }
        // the public test network: its fetchers, unless the person set others
        if settings.fetchers.is_empty()
            && cfg.net == "goosecoin-3-test"
            && cfg.test_params.is_empty()
            && cfg.genesis_time == Some(TEST_NET_GENESIS)
        {
            settings.fetchers = TEST_NET_FETCHERS.iter().map(|s| s.to_string()).collect();
        }
        // goosecoin-3: its fetchers, unless the person set others
        if settings.fetchers.is_empty() && cfg.net == "goosecoin-3" {
            settings.fetchers = LAUNCH_FETCHERS.iter().map(|s| s.to_string()).collect();
        }
        // goosecoin-main: its fetchers, unless the person set others
        if settings.fetchers.is_empty() && cfg.net == "goosecoin-main" {
            settings.fetchers = MAIN_FETCHERS.iter().map(|s| s.to_string()).collect();
        }
        if edition == Edition::Mini && settings.pool_url.is_empty() {
            return Err("without its own node the wallet needs a goose pool: start it with --pool URL".into());
        }
        settings.threads = settings.threads.clamp(1, max_threads());
        goose_node::mine::rx::set_classic(settings.classic_mining);
        // a save that fails (a full disk) does not keep the wallet from opening: the settings count for this run
        let save_note = if save { settings.save(&cfg.data).err() } else { None }.map(|e| {
            goose_node::net::guard::log::warn(&format!("the settings were not saved at the start: {e}"));
            format!("The wallet could not save its settings ({e}). Free some space on the disk, then restart the wallet. Your keys and your GOOSE are safe.")
        });
        crate::proxy::hold(unread);
        crate::proxy::set(&settings.proxy)?;
        // an own node that cannot start does not keep the wallet from opening: it opens without one and says why
        // (`chain.status`). A look (--check) is there to find out, so it fails
        let pool = run_pool.as_deref().unwrap_or(&settings.pool_url);
        let (engine, trouble) = match start_engine(&cfg, &p, edition, pool) {
            Ok(e) => (e, None),
            Err(t) if !save => return Err(t.text),
            Err(t) => {
                goose_node::net::guard::log::error(&format!("the wallet opens without its own node: {}", t.text));
                (Engine { edition, full: None, light: None }, Some(t))
            }
        };
        let mut again = Again::default();
        if trouble.is_some() {
            again.failed();
        }
        let watch = match science_availability {
            ScienceAvailability::Enabled => crate::science::Watch::with_bundle(crate::bundle::Bundle::find(&cfg.net)),
            ScienceAvailability::Disabled { .. } => {
                let mut watch = crate::science::Watch::default();
                watch.client = "none";
                watch
            }
        };
        // a restart into an update: mining and science carry on as they were. Science resumes only if the
        // person's own switch still says on (never a pause, never science that was off).
        // After a crash nothing carries on, whatever a note says.
        let note = take_restart_note(&cfg.data).filter(|_| !after_crash);
        // Every other start (after a quit, a crash, or a restart that is long over) reads "off" until the person turns
        // science on, whether or not BOINC took the last run's stop. A pause is left to run out, as always.
        if save && note.is_none() && settings.paused_until == 0 {
            settings.gpu_on = false;
        }
        let science_again = note.is_some_and(|(_, sci)| sci) && settings.gpu_on && settings.paused_until == 0;
        let mining_again = note.is_some_and(|(m, _)| m) && !unread;
        let opens = save && (mining_again || settings.open_alone && !settings.mining_waits);
        // mining was off as an update's restart began: it stays off, whatever the settings say
        let mines = note.is_none_or(|(m, _)| m);
        let throttle = crate::throttle::Throttle::new(&cfg.data);
        let b = Arc::new(Backend {
            started: std::time::Instant::now(),
            file: cfg.data.join("wallet.key"),
            copy_dirs: Mutex::new(Vec::new()),
            last_copy: Mutex::new(None),
            file_lock: Mutex::new(()),
            inner: Mutex::new(Inner {
                keys: None,
                key_kept: None,
                settings,
                run_pool,
                activity: Activity::load(&cfg.data),
                send_quotes: VecDeque::new(),
                foreground_offer: None,
                contacts: crate::contacts::Book::load(&cfg.data),
                mining_on: false,
                stop_owed: None,
                last: None,
                last_tip: None,
                closed_check: true,
                catching_up: false,
                drips: None,
                height: None,
                signin_until: 0,
                pool_name: None,
                pool_switch: pool_switch::Switch::default(),
                pool_health: PoolHealth::default(),
                resent_at: now(),
                schedule_run: 0,
                rest_stopped: false,
                schedule_retry: 0,
            }),
            events: Mutex::new(Vec::new()),
            p,
            cfg,
            science_availability,
            engine: Mutex::new(engine),
            engine_gate: Mutex::new(()),
            trouble: Mutex::new(trouble),
            again: Mutex::new(again),
            save_note,
            mining_gate: Mutex::new(()),
            science_abort: watch.abort_handle(),
            science: Arc::new(Mutex::new(watch)),
            throttle: Mutex::new(throttle),
            account: crate::account::Account::new(),
            closed: AtomicBool::new(false),
            science_resume: AtomicBool::new(science_again),
            restart_mining: AtomicBool::new(mining_again),
            key_file_said: AtomicU8::new(KeyFile::Good as u8),
            science_in_tick: AtomicBool::new(false),
            last_touch: AtomicU64::new(now()),
            update,
            link: Arc::new(Mutex::new(Link::default())),
            sending: Mutex::new(()),
            looks: Mutex::new(tracker::Schedule::default()),
            faucet,
        });
        if save {
            // The start is complete: from here a wallet runs on the folder. Only a quit takes the mark away
            // (`shut`), so a start that finds it knows the last run ended some other way (#158). A start that
            // failed above has not set it. A mark that cannot be written only means a crash is not noticed.
            let mut i = lock(&b.inner);
            i.settings.running = true;
            i.settings.on_trial = false; // `open_by_itself` sets it, when it mines
            let _ = i.settings.save(&b.cfg.data);
        }
        if opens {
            b.open_by_itself(mines);
        }
        Ok(b)
    }

    /// One command from the screens (UI-CONTRACT.md). Always an object with `ok`.
    pub fn call(&self, name: &str, args: &Value) -> Value {
        // a bug reached by a remote answer is a refused command, never a dead wallet
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dispatch(name, args)))
            .unwrap_or_else(|_| Err("the wallet hit a bug on this command; nothing was sent".into()));
        self.answer(r)
    }

    fn dispatch(&self, name: &str, args: &Value) -> R {
        if let Some(reason) = self.science_availability.disabled_reason() {
            match name {
                "science.sign_in" | "science.create_account" | "science.sign_in_key" | "science.use_installed_account"
                | "science.join_team" | "science.sign_out" => return Err(reason.into()),
                _ => {}
            }
        }
        match name {
            "app.info" => self.info(),
            "app.open_link" => self.open_link(args),
            "wallet.create" => self.create(args, None),
            "wallet.restore" => self.restore(args),
            "wallet.unlock" => self.unlock(args),
            "wallet.lock" => self.lock(),
            "wallet.backup" => self.backup(),
            "wallet.show_copy" => self.show_copy(),
            "wallet.import" => self.import(args),
            "wallet.put_back" => self.put_back(),
            "app.touch" => {
                self.touch();
                Ok(json!({}))
            }
            "wallet.words" => self.words(args),
            "wallet.recover" => self.recover(args),
            "wallet.password" => self.change_password(args),
            "wallet.balance" => self.balance(),
            "wallet.check_address" => self.check_address(args),
            "contacts.list" => self.contacts_list(),
            "contacts.save" => self.contacts_save(args),
            "contacts.delete" => self.contacts_delete(args),
            "wallet.quote" => self.quote_intent(args),
            "wallet.send" => self.send(args),
            "wallet.activity" => self.activity(),
            "message.sign" => self.message_sign(args),
            "message.verify" => self.message_verify(args),
            "mining.status" => self.mining_status(),
            "mining.set" => self.mining_set(args),
            "chain.status" => self.chain_status(),
            "node.renew" => self.node_renew(),
            "chain.blocks" => self.chain_blocks(args),
            "chain.block" => self.chain_block(args),
            "chain.tx" => self.chain_tx(args),
            "chain.address" => self.chain_address(args),
            "chain.stats" => self.chain_stats(),
            "explorer.read" => self.explorer_read(if self.cfg.net == "goosecoin-main" { MAIN_EXPLORER } else { "" }, args),
            "pool.health" => self.pool_health(),
            "pool.stats" => self.pool_stats(),
            "pool.team" => self.pool_team(),
            "pool.science" => self.pool_science(),
            "faucet.status" => {
                let sess = self.faucet_session()?;
                self.faucet.status(&sess, args)
            }
            "faucet.attempt.start" => {
                let sess = self.faucet_session()?;
                self.faucet.attempt_start(&sess, args)
            }
            "faucet.attempt.pickup" => {
                let sess = self.faucet_session()?;
                self.faucet.attempt_pickup(&sess, args)
            }
            "faucet.attempt.bite" => {
                let sess = self.faucet_session()?;
                self.faucet.attempt_bite(&sess, args)
            }
            "faucet.attempt.claim" => {
                let sess = self.faucet_session()?;
                self.faucet.attempt_claim(&sess, args)
            }
            "faucet.attempt.check" => {
                let sess = self.faucet_session()?;
                self.faucet.attempt_check(&sess, args)
            }
            "faucet.rocket.invoice" => {
                let sess = self.faucet_session()?;
                self.faucet.rocket_invoice(&sess, args)
            }
            "faucet.rocket.check" => {
                let sess = self.faucet_session()?;
                self.faucet.rocket_check(&sess, args)
            }
            "faucet.rocket.cancel" => {
                let sess = self.faucet_session()?;
                self.faucet.rocket_cancel(&sess, args)
            }
            "faucet.rocket.fire" => {
                let sess = self.faucet_session()?;
                self.faucet.rocket_fire(&sess, args)
            }
            "faucet.prepare" => {
                let sess = self.faucet_session()?;
                self.faucet.prepare(&sess, args)
            }
            "report.send" => self.report_send(args),
            "settings.get" => self.settings_get(),
            "settings.set" => self.settings_set(args),
            "science.status" => self.science_status(),
            "science.set" => self.science_set(args),
            "update.check" => Ok(self.update.check_now()),
            "update.now" => self.update.install_now(),
            "science.link" => self.science_link(args),
            "science.allow_move" => self.science_allow_move(args),
            "science.sign_in" => self.science_sign_in(args),
            "science.create_account" => self.science_create_account(args),
            "science.sign_out" => self.science_sign_out(),
            "science.join_team" => self.science_join_team(),
            "science.sign_in_key" => self.science_sign_in_key(args),
            "science.use_installed_account" => self.science_use_installed_account(),
            "app.quit" => {
                self.close();
                Ok(json!({}))
            }
            _ => Err(format!("{name:?} is not a command of this wallet")),
        }
    }

    fn answer(&self, r: R) -> Value {
        match r {
            Ok(Value::Object(mut o)) => {
                o.insert("ok".into(), Value::Bool(true));
                Value::Object(o)
            }
            Ok(v) => json!({"ok": true, "value": v}),
            Err(e) => {
                // a fixed word for the two states a screen acts on
                let code = match e.as_str() {
                    "the wallet is locked" => Value::from("locked"),
                    NO_WALLET => Value::from("no_wallet"),
                    _ => Value::Null,
                };
                json!({"ok": false, "error": e, "code": code})
            }
        }
    }

    pub fn take_events(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut *lock(&self.events))
    }

    fn event(&self, name: &str, v: Value) {
        let mut e = lock(&self.events);
        if e.len() < 256 {
            e.push((name.to_string(), v));
        }
    }

    pub fn edition(&self) -> Edition {
        lock(&self.engine).edition
    }

    fn full(&self) -> Option<Arc<crate::full::FullNode>> {
        lock(&self.engine).full.clone()
    }

    fn light(&self) -> Option<Arc<crate::light::Light>> {
        lock(&self.engine).light.clone()
    }

    /// Light mode and the wallet's own node, switched while the app runs: the new one starts first
    /// (so a failure leaves the old one running), then mining moves over and the old one stops.
    ///
    /// Choosing the own node again while it is not running tries to start it again.
    fn switch(&self, own_node: bool) -> Result<(), String> {
        let _one = lock(&self.engine_gate);
        self.switch_gated(own_node)
    }

    fn switch_gated(&self, own_node: bool) -> Result<(), String> {
        let ed = if own_node { Edition::Full } else { Edition::Mini };
        if ed == self.edition() && !self.node_down() {
            if ed == Edition::Mini {
                *lock(&self.trouble) = None; // light mode is chosen: a switch that failed before is over
            }
            return Ok(());
        }
        let pool = lock(&self.inner).pool_url().to_string();
        if ed == Edition::Mini && pool.is_empty() {
            return Err("light mode needs a goose pool: type its address in the Mine tab first".into());
        }
        if ed == Edition::Mini {
            self.pool_text_ok(&pool)?; // a mistyped --pool never replaces the saved one
        }
        // the wallet's own next try stays when it was: the person's click does not put it off
        let new = start_engine(&self.cfg, &self.p, ed, &pool).map_err(|t| {
            *lock(&self.trouble) = Some(t.clone());
            t.text
        })?;
        // saved before the switch: a save that fails leaves the old engine running and the setting as it was
        {
            let mut i = lock(&self.inner);
            let old = (i.settings.own_node, i.settings.pool_url.clone(), i.settings.solo);
            i.settings.own_node = own_node;
            // as at a light start with --pool: a restart goes on with the pool this wallet reads and sends through
            if let Some(url) = i.run_pool.as_ref().filter(|_| ed == Edition::Mini) {
                i.settings.pool_url = url.clone();
                i.settings.solo = false;
            }
            if let Err(e) = i.settings.save(&self.cfg.data) {
                (i.settings.own_node, i.settings.pool_url, i.settings.solo) = old;
                drop(i);
                stop_engine(&new);
                return Err(e);
            }
            if own_node != old.0 {
                i.pool_health.reset();
            }
        }
        let old = std::mem::replace(&mut *lock(&self.engine), new);
        *lock(&self.trouble) = None;
        *lock(&self.again) = Again::default();
        stop_engine(&old);
        {
            let mut i = lock(&self.inner);
            i.last = None; // the other source's balance is not a change to report
            i.last_tip = None;
            i.height = None;
        }
        // mining that is on moves over (also mining that was switched on while the node was not running)
        let _ = self.refresh_mining(Tell::Engine);
        Ok(())
    }

    /// Every tick, also of a locked wallet: an own node whose store failed is stopped, since it cannot go on (blocks it
    /// had taken off its lists come back only when the store is read again), and one that is not running is started
    /// again after a pause. Its folder stays as it is.
    fn node_watch(&self) {
        let _one = lock(&self.engine_gate);
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        match self.engine_now() {
            (Edition::Full, Some(f)) => {
                if let Some(fault) = f.fault() {
                    let mut t = crate::full::store_trouble("the node stopped", &fault);
                    t.stopped = true;
                    {
                        let mut a = lock(&self.again);
                        t.renew &= a.stops > 0; // once can pass: starting again comes first
                        a.stops += 1;
                        a.failed();
                    }
                    *lock(&self.trouble) = Some(t);
                    lock(&self.engine).full = None;
                    f.stop();
                    self.event("node", self.trouble());
                } else if lock(&self.again).up.is_some_and(|t| t.elapsed() >= WELL_AFTER) {
                    *lock(&self.again) = Again::default();
                    *lock(&self.trouble) = None;
                    self.event("node", Value::Null);
                }
            }
            (Edition::Full, None) if lock(&self.again).at.is_some_and(|t| Instant::now() >= t) => self.node_again(),
            _ => {}
        }
    }

    fn node_again(&self) {
        let pool = lock(&self.inner).pool_url().to_string();
        match start_engine(&self.cfg, &self.p, Edition::Full, &pool) {
            Ok(new) => {
                {
                    let mut e = lock(&self.engine);
                    if self.closed.load(Ordering::SeqCst) {
                        drop(e);
                        return stop_engine(&new); // the wallet closed meanwhile
                    }
                    *e = new;
                }
                {
                    let mut a = lock(&self.again);
                    (a.at, a.up) = (None, Some(Instant::now()));
                }
                // the folder has just opened: what a failed start said against it no longer holds
                if let Some(t) = lock(&self.trouble).as_mut() {
                    t.renew &= t.stopped;
                }
                goose_node::net::guard::log::info("the wallet's own node was started again");
                let _ = self.refresh_mining(Tell::Engine);
            }
            Err(t) => {
                goose_node::net::guard::log::warn(&format!("the wallet's own node did not start again: {}", t.text));
                *lock(&self.trouble) = Some(t);
                lock(&self.again).failed();
            }
        }
        self.event("node", self.trouble());
    }

    /// The person's own word (never by itself): the folder of an own node that cannot start, or that keeps stopping, is
    /// put aside, whole, and the node starts in a new one, where it downloads the chain again. Also from light mode,
    /// after a switch to the own node that failed.
    fn node_renew(&self) -> R {
        let _one = lock(&self.engine_gate);
        let full = self.full();
        if full.is_some() && lock(&self.trouble).is_none() {
            return Err("your own node is running: its folder stays as it is".into());
        }
        if !lock(&self.trouble).as_ref().is_some_and(|t| t.renew) {
            return Err("a new folder would not help your own node: its folder stays as it is".into());
        }
        if let Some(f) = full {
            lock(&self.engine).full = None;
            lock(&self.again).failed(); // should the rest fail, it is started again as it was
            f.stop();
        }
        let kept = crate::full::set_aside(&self.cfg.data)?.display().to_string();
        goose_node::net::guard::log::info(&format!("the node's folder is kept as {kept}; the node starts in a new one"));
        self.switch_gated(true).map_err(|e| format!("{e} (the old folder is kept as {kept})"))?;
        Ok(json!({"kept": kept}))
    }

    /// The wallet is set to its own node, and that is not running.
    fn node_down(&self) -> bool {
        matches!(self.engine_now(), (Edition::Full, None))
    }

    /// The edition and its node in one look (the two never come from either side of a change).
    fn engine_now(&self) -> (Edition, Option<Arc<crate::full::FullNode>>) {
        let e = lock(&self.engine);
        (e.edition, e.full.clone())
    }

    /// `trouble` as the screens get it, or null: `{text, renew, running, retry}`.
    fn trouble(&self) -> Value {
        let running = self.full().is_some();
        let retry = lock(&self.again).at.map(|t| t.saturating_duration_since(Instant::now()).as_secs());
        lock(&self.trouble).as_ref().map_or(Value::Null, |t| {
            json!({"text": t.text, "renew": t.renew, "running": running, "retry": retry})
        })
    }

    /// Where the chain is read: the own node, or the pool in light mode. Never the pool in place of an own node that
    /// is not running: it would learn the wallet's address, which the person chose against.
    fn url(&self) -> Result<String, String> {
        let (edition, full) = self.engine_now();
        match (edition, full) {
            (_, Some(f)) => Ok(f.url.clone()),
            (Edition::Mini, None) => Ok(self.mining_pool_url()),
            (Edition::Full, None) => {
                let why = lock(&self.trouble).as_ref().map(|t| format!(": {}", t.text)).unwrap_or_default();
                Err(format!("your own node is not running{why}"))
            }
        }
    }

    /// The pool mining goes to: the chosen one, or its built-in backup while the main pool is silent.
    fn mining_pool_url(&self) -> String {
        let i = lock(&self.inner);
        match pool_switch::backup_of(&self.cfg.net, i.pool_url()) {
            Some(b) if i.pool_switch.on_backup => b.to_string(),
            _ => i.pool_url().to_string(),
        }
    }

    /// Seconds the pool mined for has not answered at all (0 while it answers, or when not mining for a pool).
    fn pool_quiet(&self) -> u64 {
        if let Some(f) = self.full() {
            return f.status().get("member").and_then(|m| m.get("quiet")).and_then(Value::as_u64).unwrap_or(0);
        }
        self.light().map_or(0, |l| l.seen().quiet())
    }

    /// Every tick: mining for the built-in pool moves to its backup after a long silence and back once the main
    /// pool answers again (`pool_switch`). It only moves mining that is on; it never turns mining on.
    fn pool_switch_tick(&self, ours: bool, quiet: u64, answers: impl Fn(&str, &Params) -> bool) {
        let (mut step, attempt) = {
            let mut i = lock(&self.inner);
            let main_quiet = if i.pool_health.backup_in_use { 0 } else { quiet };
            i.pool_health.observe_main_quiet(main_quiet);
            let step = i.pool_switch.look(now(), ours, quiet);
            let at = i.pool_health.at();
            if step == Step::ToBackup {
                i.pool_health.collect();
                i.pool_health.backup_attempt = Some(at);
            }
            (step, at)
        };
        if step == Step::Ask {
            // the main pool's own page, a minute or more apart and only while mining runs on the backup
            let back = answers(MAIN_POOL, &self.p);
            step = lock(&self.inner).pool_switch.asked(now(), back);
        }
        // a move only to a backup that answers: when this computer's own internet is down, both pools are
        // silent, and mining stays where it is (it goes on at once at the main pool when the internet is back)
        if step == Step::ToBackup && !answers(pool_switch::MAIN_BACKUP_POOL, &self.p) {
            self.undo_pool_move(step, attempt);
            return;
        }
        let to = match step {
            Step::ToBackup => "mining moved to the backup goose pool: the goose pool has not answered for a minute",
            Step::ToMain => "mining moved back to the goose pool: it answers again",
            _ => return,
        };
        match self.refresh_mining(Tell::PoolMove) {
            // the other pool reads the same chain: what came in meanwhile is listed as ever (one that lags is waited
            // for, `behind_last_look`)
            Ok(true) => goose_node::net::guard::log::info(to),
            // mining stopped meanwhile (or the person chose another pool): nothing to move
            Ok(false) => {
                let mut i = lock(&self.inner);
                i.pool_switch = pool_switch::Switch::default();
                i.pool_health.clear_backup_attempts();
            }
            Err(e) => {
                goose_node::net::guard::log::warn(&format!("the pool move did not take: {e}"));
                self.undo_pool_move(step, attempt);
            }
        }
    }

    fn undo_pool_move(&self, step: Step, attempt: u64) {
        let mut i = lock(&self.inner);
        i.pool_switch.undo(step, now());
        if step == Step::ToBackup {
            i.pool_health.backup_move_failed(attempt);
        }
    }

    /// Mining for goosecoin-main's built-in pool is on (the only mining `pool_switch` ever moves).
    fn mining_builtin_pool(&self) -> bool {
        let built_in = {
            let i = lock(&self.inner);
            i.mining_on && pool_switch::backup_of(&self.cfg.net, i.pool_url()).is_some()
        };
        built_in && self.mode() == "pool"
    }

    /// Mining for a pool is on and the miner's sign-in is in its last hour, or it never got one.
    fn signin_due(&self) -> bool {
        let due = {
            let i = lock(&self.inner);
            i.mining_on && i.signin_until < now() + 3600
        };
        due && self.mode() == "pool"
    }

    /// Mining that is on, told again where to go and with a fresh sign-in (a pool move, the sign-in renewed).
    /// Checked under the mining gate, so a stop that came first is never undone. Ok(false): nothing to do, as
    /// `why` says.
    fn refresh_mining(&self, why: Tell) -> Result<bool, String> {
        let _gate = lock(&self.mining_gate);
        let still = match why {
            Tell::Engine => lock(&self.inner).mining_on,
            Tell::PoolMove => self.mining_builtin_pool(),
            Tell::SignIn => self.signin_due(),
        };
        if !still || self.keys().is_err() {
            return Ok(false);
        }
        self.apply_mining_gated(true, None).map(|_| true)
    }

    fn client(&self) -> Result<NodeClient, String> {
        let url = self.url()?;
        if self.full().is_none() {
            self.pool_url_ok(&url)?;
        }
        NodeClient::new(&url, &self.p)
    }

    /// The pool gets the wallet's sign-in and, for the Mini, shows its balance: https, or this
    /// computer (or a private network when private peers are allowed, for tests).
    fn pool_url_ok(&self, url: &str) -> Result<(), String> {
        pool_url_ok(&self.cfg, url)
    }

    fn keys(&self) -> Result<Arc<Keys>, String> {
        let i = lock(&self.inner);
        i.keys.clone().ok_or_else(|| {
            if i.key_kept.is_some() || self.file.exists() {
                "the wallet is locked"
            } else {
                NO_WALLET
            }
            .to_string()
        })
    }

    /// The key file's text, for every command that reads it: the text kept from when this run opened the wallet, or
    /// else the file on the disk. A file that was damaged since, or put there by somebody else, is never asked.
    fn key_text(&self) -> Result<Zeroizing<String>, String> {
        if let Some(kept) = lock(&self.inner).key_kept.clone() {
            return Ok(kept);
        }
        let bytes = crate::store::read_patiently(&self.file).map(Zeroizing::new).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => NO_WALLET.to_string(),
            _ => format!("cannot read the key file: {e}"),
        })?;
        std::str::from_utf8(&bytes).map(|t| Zeroizing::new(t.to_string())).map_err(|_| "this is not a key file".into())
    }

    /// How the key file on the disk compares with the one this run opened or wrote.
    fn key_file_state(&self) -> KeyFile {
        use std::io::Read;
        let Some(kept) = lock(&self.inner).key_kept.clone() else { return KeyFile::Good };
        let mut file = Zeroizing::new(Vec::new());
        match std::fs::File::open(&self.file).and_then(|f| f.take(64 * 1024).read_to_end(&mut file)) {
            Ok(_) if same_json(&file, kept.as_bytes()) => KeyFile::Good,
            Ok(_) => KeyFile::Wrong,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => KeyFile::Gone,
            Err(_) if self.file.is_dir() => KeyFile::Wrong,
            Err(_) => KeyFile::Unknown,
        }
    }

    /// The key file on the disk is gone, damaged or another one, so this run holds the last copy of the key it
    /// knows of: the person is asked before the wallet quits.
    pub fn key_at_risk(&self) -> bool {
        matches!(self.key_file_state(), KeyFile::Gone | KeyFile::Wrong)
    }

    /// The address of the wallet opened in this run: with its key file gone, only this wallet may be written there.
    fn kept_address(&self) -> Option<String> {
        let kept = lock(&self.inner).key_kept.clone()?;
        keyfile::read_head(&kept).ok().map(|h| h.addr)
    }

    /// Every tick, also of a locked wallet: the screens hear when the key file went or changed, and when it is back.
    fn key_file_look(&self) {
        // a command that writes the key file right now: the next tick looks
        let Ok(_one) = self.file_lock.try_lock() else { return };
        let s = self.key_file_state();
        if s != KeyFile::Unknown && self.key_file_said.swap(s as u8, Ordering::SeqCst) != s as u8 {
            self.event("key_file", s.to_json());
        }
    }

    /// The `key_file` event that makes the screens ask before a quit.
    pub fn key_file_quit_event(&self) -> Value {
        let mut v = self.key_file_state().to_json();
        v["quit"] = json!(true);
        v
    }

    /// Writes the key file again, byte for byte as it was, where it is gone. Never over a file that is there.
    fn put_back(&self) -> R {
        let _one = lock(&self.file_lock);
        let kept = lock(&self.inner).key_kept.clone();
        let Some(text) = kept else {
            return Err(if self.file.exists() { "the wallet is locked" } else { NO_WALLET }.into());
        };
        let there = || std::fs::read(&self.file).map(Zeroizing::new).is_ok_and(|b| b.as_slice() == text.as_bytes());
        if self.file.exists() {
            if there() {
                return Ok(json!({}));
            }
            return Err(format!(
                "another file, or a damaged one, is in the key file's place: move wallet.key out of the folder {} first. \
                 Nothing was written.",
                self.cfg.data.display()
            ));
        }
        make_data_dir(&self.cfg.data)?;
        keyfile::write_new(&self.file, &text)?;
        if !there() {
            return Err("the key file did not stay where it was written. Something on this PC may be taking it away, such as an antivirus: write down your 24 words now.".into());
        }
        Ok(json!({}))
    }

    /// Puts a newly sealed key file in place: over the old one (`keyfile::replace`: the same key only), or as a new
    /// file when it is gone.
    fn write_sealed(&self, text: &str) -> Result<(), String> {
        if self.key_file_state() == KeyFile::Gone {
            make_data_dir(&self.cfg.data)?;
            return keyfile::write_new(&self.file, text);
        }
        keyfile::replace(&self.file, text)
    }

    fn faucet_session(&self) -> Result<crate::faucet::SessionTicket, String> {
        let i = lock(&self.inner);
        let addr = match &i.keys {
            Some(k) => k.address(),
            None => {
                return Err(if self.file.exists() || i.key_kept.is_some() {
                    "the wallet is locked"
                } else {
                    "there is no wallet yet"
                }
                .to_string());
            }
        };
        self.faucet.capture_session(&addr)
    }

    fn source(&self) -> &'static str {
        match self.edition() {
            Edition::Full => "your node",
            Edition::Mini => "reported by the pool",
        }
    }

    // ------------------------------------------------------------------ the app
    fn info(&self) -> R {
        let moving = self.move_seen().map(|u| u.to_string());
        let open = lock(&self.inner).keys.is_some();
        let head = self.key_text().ok().and_then(|t| keyfile::read_head(&t).ok());
        if head.is_none() && self.file.exists() {
            // never "none": the screens would offer a new wallet where a key file already is
            return Err(format!(
                "The key file on this PC cannot be read or is damaged, or another file took its place. Nothing was changed. Move \
                 wallet.key out of the folder {}, then try again: the wallet then takes your 24 words or a copy of \
                 your key file.",
                self.cfg.data.display()
            ));
        }
        let file = self.key_file_state();
        let wallet = match (open, &head) {
            (true, _) => "open",
            (false, Some(_)) => "locked",
            (false, None) => "none",
        };
        let mut info = json!({"edition": self.edition().name(), "version": VERSION, "net": self.cfg.net, "wallet": wallet,
                  "protected": head.as_ref().is_some_and(|h| h.protected),
                  "passphrase": head.as_ref().is_some_and(|h| h.passphrase),
                  "address": head.map(|h| h.addr), "key_file_gone": file == KeyFile::Gone, "key_file_wrong": file == KeyFile::Wrong,
                  "science_move": moving.filter(|_| wallet == "locked"),
                  "settings_unread": lock(&self.inner).settings.unread.is_some(),
                  "faucet": self.faucet.info(),
                  "links": {"kessler_team": LINKS[0], "source": LINKS[1], "explorer": LINKS[2], "kessler_signup": LINKS[3]},
                  "kessler_invite": crate::kessler::INVITE});
        if let Some(reason) = self.science_availability.disabled_reason() {
            info["science_disabled_reason"] = json!(reason);
        }
        Ok(info)
    }

    fn open_link(&self, a: &Value) -> R {
        let url = arg_str(a, "url")?;
        if !LINKS.contains(&url) {
            return Err("the wallet opens only its own links".into());
        }
        crate::open_url(url)?;
        Ok(json!({}))
    }

    // ------------------------------------------------------------------ the wallet
    fn create(&self, a: &Value, from_words: Option<&[u8; 32]>) -> R {
        let _one = lock(&self.file_lock);
        if self.file.exists() {
            return Err("this PC has a wallet already".into());
        }
        let kept = self.kept_address();
        if kept.is_some() && from_words.is_none() {
            return Err(KEY_FILE_GONE.into());
        }
        let pw = new_password_arg(a, "password", "password")?;
        let pp = secret_arg(a, "passphrase", "passphrase")?;
        if let Some(pp) = &pp {
            if from_words.is_none() {
                words::new_passphrase_ok(pp)?;
            } else {
                words::passphrase_ok(pp)?;
            }
        }
        let pps = pp.as_ref().map(|p| p.as_str());
        let keys = match from_words {
            Some(w) => Keys::from_words(w, pps)?,
            None => Keys::generate(pps)?,
        };
        if kept.is_some_and(|k| k != keys.address()) {
            return Err(KEY_FILE_GONE.into());
        }
        make_data_dir(&self.cfg.data)?;
        let text = Zeroizing::new(keyfile::seal(&keys, &self.cfg.net, pw.as_ref().map(|p| p.as_bytes()))?);
        keyfile::write_new(&self.file, &text)?;
        let mut warnings = vec![];
        if pw.is_none() {
            warnings.push("No password: anyone who can read the wallet's file on this PC can spend from it.");
        }
        if keys.has_passphrase() {
            warnings.push(PASSPHRASE_WARNING);
        }
        let mut v = json!({"address": keys.address(), "warnings": warnings});
        if from_words.is_none() {
            v["words"] = Value::from(keys.words().as_str());
        }
        self.opened(Arc::new(keys), text);
        Ok(v)
    }

    fn restore(&self, a: &Value) -> R {
        let w = words::from_words(arg_str(a, "words")?)?;
        let mut v = self.create(a, Some(&w))?;
        v.as_object_mut().unwrap().remove("words");
        Ok(v)
    }

    /// The password on this PC is forgotten: the 24 words (and the passphrase, when the wallet has one)
    /// bring the same key back, and the key file is sealed again with a new password. Words for another
    /// wallet change nothing: this PC's key file is never swapped for a different key.
    fn recover(&self, a: &Value) -> R {
        let _one = lock(&self.file_lock);
        if lock(&self.inner).keys.is_some() {
            return Err("the wallet is open: change its password in Settings".into());
        }
        let text = self.key_text()?;
        let head = keyfile::read_head(&text)?;
        let w = words::from_words(arg_str(a, "words")?)?;
        let pw = new_password_arg(a, "password", "password")?;
        let pp = secret_arg(a, "passphrase", "passphrase")?;
        match (&pp, head.passphrase) {
            (None, true) => return Err("this wallet has a passphrase: type it with the words".into()),
            (Some(_), false) => return Err("this wallet has no passphrase: leave it empty".into()),
            (Some(p), true) => words::passphrase_ok(p)?,
            (None, false) => {}
        }
        let keys = Keys::from_words(&w, pp.as_ref().map(|p| p.as_str()))?;
        if keys.address() != head.addr {
            return Err(if head.passphrase {
                "these words and this passphrase open a different wallet, not the one on this PC: nothing changed"
            } else {
                "these words open a different wallet, not the one on this PC: nothing changed"
            }
            .into());
        }
        let new = self.seal_checked(&keys, &head.net, pw.as_ref().map(|p| p.as_bytes()))?;
        self.write_sealed(&new)?;
        self.remove_old_leftover(&new, &head.addr, &head.net);
        let mut warnings = vec![];
        if pw.is_none() {
            warnings.push("No password: anyone who can read the wallet's file on this PC can spend from it.");
        }
        let address = keys.address();
        self.opened(Arc::new(keys), new);
        Ok(json!({"address": address, "warnings": warnings}))
    }

    /// A new password for the open wallet: the current one (when there is one) opens the key file, and it
    /// is sealed again with the new one. A wallet without a password gets one here.
    fn change_password(&self, a: &Value) -> R {
        let _one = lock(&self.file_lock);
        let open = self.keys()?;
        let text = self.key_text()?;
        let head = keyfile::read_head(&text)?;
        let cur = secret_arg(a, "password", "password")?;
        if head.protected && cur.is_none() {
            return Err("type the wallet's current password".into());
        }
        let new = new_password_arg(a, "new_password", "new password")?.ok_or("choose a new password")?;
        let (_, keys) = keyfile::open(&text, cur.as_ref().map(|p| p.as_bytes()))?;
        if keys.addr != open.addr {
            return Err("the key file on this PC is not the open wallet's: nothing changed".into());
        }
        let sealed = self.seal_checked(&keys, &head.net, Some(new.as_bytes()))?;
        self.write_sealed(&sealed)?;
        self.remove_old_leftover(&sealed, &head.addr, &head.net);
        lock(&self.inner).key_kept = Some(sealed);
        self.password_ends_open_alone();
        Ok(json!({"protected": true}))
    }

    /// Reads a regular, non-symlink file up to 64 KiB, verifying identity across metadata and open.
    fn read_regular_file(path: &std::path::Path) -> Option<Zeroizing<Vec<u8>>> {
        use std::io::Read;
        let sm = std::fs::symlink_metadata(path).ok()?;
        if !sm.is_file() {
            return None;
        }
        let f = std::fs::File::open(path).ok()?;
        let fm = f.metadata().ok()?;
        if !fm.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if sm.dev() != fm.dev() || sm.ino() != fm.ino() {
                return None;
            }
        }
        let cap = usize::try_from(fm.len()).unwrap_or(64 * 1024 + 1).min(64 * 1024 + 1);
        let mut buf = Zeroizing::new(Vec::with_capacity(cap));
        f.take(64 * 1024 + 1).read_to_end(&mut buf).ok()?;
        if buf.len() > 64 * 1024 {
            return None;
        }
        Some(buf)
    }

    /// Versions up to 1.0.4 wrote the key file as `wallet.new` first, and a crash could leave that behind: for a
    /// wallet without a password, the key in plain text. Once the key file is open or sealed again it goes, only if
    /// `wallet.key` and `wallet.new` have distinct path names, both are regular non-symlink files, `wallet.key` on
    /// disk matches the known-good `live_text`, and `wallet.new` is a key file for the same `(addr, net)`. Anything
    /// else stays.
    fn remove_old_leftover(&self, live_text: &str, addr: &str, net: &str) {
        let old = self.file.with_extension("new");
        if old == self.file {
            return;
        }
        let Some(disk_live) = Self::read_regular_file(&self.file) else {
            return;
        };
        if !same_json(&disk_live, live_text.as_bytes()) {
            return;
        }
        let Some(old_bytes) = Self::read_regular_file(&old) else {
            return;
        };
        let Ok(old_text) = std::str::from_utf8(&old_bytes) else {
            return;
        };
        if Self::leftover_head_matches(old_text, addr, net) {
            let _ = std::fs::remove_file(&old);
        }
    }

    /// Checks whether a legacy `wallet.new` JSON file has a valid key-file header for `(addr, net)` and the key
    /// itself (`sealed` with a password, `secret` without), and wipes all parsed JSON strings (including plaintext
    /// `secret` and `words`) before drop.
    fn leftover_head_matches(text: &str, addr: &str, net: &str) -> bool {
        let Ok(mut v) = serde_json::from_str::<Value>(text) else {
            return false;
        };
        let ok = v.as_object().is_some_and(|obj| {
            obj.get("file").and_then(Value::as_str) == Some(keyfile::FILE_KIND)
                && obj.get("version").and_then(Value::as_u64) == Some(keyfile::VERSION)
                && obj.get("addr").and_then(Value::as_str) == Some(addr)
                && obj.get("net").and_then(Value::as_str) == Some(net)
                && obj.get("protected").and_then(Value::as_bool).is_some()
                && obj.get(if obj["protected"] == true { "sealed" } else { "secret" }).is_some_and(Value::is_string)
                && matches!(obj.get("passphrase"), None | Some(Value::Bool(_)))
        });
        zeroize_json(&mut v);
        ok
    }

    /// A key file's text for `keys`, opened once with `password` before it may take the old file's place:
    /// a seal that would not open again never writes over the only copy.
    fn seal_checked(&self, keys: &Keys, net: &str, password: Option<&[u8]>) -> Result<Zeroizing<String>, String> {
        let text = Zeroizing::new(keyfile::seal(keys, net, password)?);
        match keyfile::open(&text, password) {
            Ok((_, k)) if k.addr == keys.addr && k.words().as_str() == keys.words().as_str() => Ok(text),
            _ => Err("the new key file did not open again: nothing changed".into()),
        }
    }

    fn unlock(&self, a: &Value) -> R {
        let _one = lock(&self.file_lock); // no other wallet is made while this one opens
        let text = self.key_text()?;
        let pw = secret_arg(a, "password", "password")?;
        let (head, keys) = keyfile::open(&text, pw.as_ref().map(|p| p.as_bytes()))?;
        self.remove_old_leftover(&text, &head.addr, &head.net);
        let address = keys.address();
        self.opened(Arc::new(keys), text);
        Ok(json!({"address": address}))
    }

    /// Opens the wallet at the start with nobody there (`open_from` decides when), here and not on the screens, so that it
    /// works with the window hidden too. No password is given: a key file that has one stays shut. `mines`: the start setting
    /// counts.
    fn open_by_itself(&self, mines: bool) {
        let _one = lock(&self.file_lock);
        let Ok(text) = self.key_text() else { return };
        let Ok((head, keys)) = keyfile::open(&text, None) else { return };
        self.remove_old_leftover(&text, &head.addr, &head.net);
        if !self.take_keys(Arc::new(keys), text, mines) {
            return;
        }
        // kept before mining starts, for the start after a crash to find. When it cannot be kept (a full disk) mining
        // waits for the person: if mining crashes the wallet, it would do so at every start. Another program can hold the
        // file for a moment, so it is tried for a second
        lock(&self.inner).settings.on_trial = true;
        let kept = (0..10).any(|_| {
            let kept = lock(&self.inner).settings.save(&self.cfg.data).is_ok();
            if !kept {
                std::thread::sleep(Duration::from_millis(100)); // the lock is free meanwhile
            }
            kept
        });
        if !kept {
            lock(&self.inner).settings.on_trial = false;
            return;
        }
        if self.mode() == "pool" {
            // the ticks sign in, until the pool answers (`signin_due`): a PC that just started may have no network yet, and
            // the window does not wait for it
            lock(&self.inner).mining_on = true;
        } else {
            let _ = self.apply_mining(true, None);
        }
    }

    /// The person opened the wallet, from the key file text `text`: mining starts if the setting says so.
    fn opened(&self, keys: Arc<Keys>, text: Zeroizing<String>) {
        if self.take_keys(keys, text, true) {
            let _ = self.apply_mining(true, None);
        }
    }

    /// The wallet is open from here. Whether mining starts with it now; `by_setting`: the start setting counts.
    fn take_keys(&self, keys: Arc<Keys>, text: Zeroizing<String>, by_setting: bool) -> bool {
        let addr_str = keys.address();
        let sender_hex = goose_rules::codec::to_hex(&keys.addr);
        let is_wallet_sender = |sender: &str| sender.eq_ignore_ascii_case(&sender_hex);
        let start = {
            let mut i = lock(&self.inner);
            i.keys = Some(keys);
            i.key_kept = Some(text);
            self.last_touch.store(now(), Ordering::SeqCst);
            i.last = None;
            i.last_tip = None;
            i.signin_until = 0;
            let recovered: Vec<crate::faucet::RecoveredPayment> = i
                .activity
                .items
                .iter()
                .filter(|x| {
                    x.kind == "sent"
                        && (!matches!(x.status, Status::Refused(_)) || x.status.refused_over_number())
                })
                .filter_map(|x| {
                    let invoice_id = x.faucet_invoice.clone()?;
                    // 1.0.8 kept signed bytes too, but had neither send intents nor an offer tip.
                    let sender = x.faucet_payment_sender();
                    if sender.is_some_and(|sender| !is_wallet_sender(sender)) {
                        return None;
                    }
                    Some(crate::faucet::RecoveredPayment {
                        invoice_id,
                        txid: x.id.clone()?,
                        to: x.other.clone()?,
                        amount_base: x.amount,
                        created_at: x.time,
                        history_only: sender.is_none()
                            || (x.faucet_sender.is_none() && x.send_intents.is_empty() && x.offer_tip.is_none()),
                    })
                })
                .collect();
            let refused_invoices: Vec<String> = i
                .activity
                .items
                .iter()
                .filter(|x| {
                    x.kind == "sent"
                        && matches!(x.status, Status::Refused(_))
                        && !x.status.refused_over_number()
                        && x.faucet_payment_sender().is_none_or(is_wallet_sender)
                })
                .filter_map(|x| x.faucet_invoice.clone())
                .collect();
            self.faucet.on_open(&addr_str, &recovered, &refused_invoices);
            // after a crash the setting waits for the person's next own instruction (#158)
            by_setting && i.settings.start_mining && !i.settings.mining_waits
        };
        self.password_ends_open_alone();
        // a restart into an update with mining on: mining carries on
        let start = start | self.restart_mining.swap(false, Ordering::SeqCst) | self.science_needs_cpu();
        if start && matches!(self.schedule_now(), Some((crate::schedule::Level::Rest, _))) {
            // the schedule's Rest is in force: mining waits, and is given back when Rest ends
            lock(&self.inner).rest_stopped = true;
            return false;
        }
        start
    }

    /// A wallet with a password never opens by itself, and does not begin to once the password is gone again.
    fn password_ends_open_alone(&self) {
        if self.key_protected() {
            let mut i = lock(&self.inner);
            if std::mem::take(&mut i.settings.open_alone) {
                let _ = i.settings.save(&self.cfg.data);
            }
        }
    }

    fn lock(&self) -> R {
        let _gate = lock(&self.mining_gate); // held until the keys are gone: a start that waits finds a locked wallet
        // the keys go whatever becomes of the stop: an error or a bug in it never leaves the wallet open
        let stop = std::panic::AssertUnwindSafe(|| self.apply_mining_gated(false, None));
        let stopped = matches!(std::panic::catch_unwind(stop), Ok(Ok(())));
        let mut i = lock(&self.inner);
        i.pool_health.reset();
        if let Some(keys) = i.keys.take() {
            i.stop_owed = (!stopped).then_some(keys.addr);
            if !stopped {
                goose_node::net::guard::log::warn("the wallet locked, but mining did not take the stop");
            }
        }
        self.faucet.on_lock();
        Ok(json!({}))
    }

    /// Every tick, also of a locked wallet: the own node is told again to stop when it did not take a lock's stop
    /// (too busy, say). Its address is enough for that, not the keys. A start since then wins.
    fn stop_again(&self) {
        if lock(&self.inner).stop_owed.is_none() {
            return;
        }
        let _gate = lock(&self.mining_gate);
        let (owed, threads) = {
            let i = lock(&self.inner);
            (i.stop_owed.filter(|_| !i.mining_on), i.settings.threads)
        };
        if let (Some(addr), Some(f)) = (owed, self.full()) {
            if f.set_mining(false, threads, addr, None).is_err() {
                return; // the next tick tries again
            }
        }
        lock(&self.inner).stop_owed = None;
    }

    /// A copy of the sealed key file in the person's Documents folder (their home folder when Documents cannot be
    /// written), never over another file. Only for a wallet with a password: a copy of an open file would be the key in plain sight.
    fn backup(&self) -> R {
        let _one = lock(&self.file_lock);
        let keys = self.keys()?;
        let text = self.key_text()?;
        let head = keyfile::read_head(&text)?;
        if !head.protected {
            return Err("add a password first: a copy without one would hold your key in plain sight".into());
        }
        if head.addr != keys.address() {
            return Err("the key file on this PC is not the open wallet's: no copy was made".into());
        }
        let mut dirs = lock(&self.copy_dirs).clone();
        if dirs.is_empty() {
            dirs = copy_dirs();
        }
        // the address after "goose1", a few letters of it: which wallet the copy is for, at a glance
        let tag: String = head.addr.chars().skip(6).filter(char::is_ascii_alphanumeric).take(8).collect();
        let mut first = None;
        for dir in &dirs {
            match save_copy(dir, &tag, &text) {
                Ok(p) => {
                    let path = p.display().to_string();
                    *lock(&self.last_copy) = Some(p);
                    return Ok(json!({"path": path, "can_show": true}));
                }
                // the reason Documents gave is the one the person can act on, not the home folder's
                Err(e) => first = first.or(Some(e)),
            }
        }
        Err(first.unwrap_or_else(|| "there is no Documents or home folder to save the copy in".into()))
    }

    /// Opens the folder of the last key file copy. The screens name no path: only the copy made here is shown.
    fn show_copy(&self) -> R {
        let p = lock(&self.last_copy).clone().ok_or("no key file copy was saved since the wallet started")?;
        if !p.is_file() {
            return Err("the copy is not where it was saved any more. If you did not move it, something on this PC did, maybe an antivirus: save it again.".into());
        }
        crate::show_in_folder(&p)?;
        Ok(json!({}))
    }

    /// A wallet from a key file copy: it must have a password, open with it and be for this network. The key
    /// is then sealed afresh with the same password (the wallet's own settings, nothing else of the copy kept)
    /// as this PC's key file, and the wallet opens. A copy without a password is refused: the 24 words are the
    /// way back for that wallet.
    fn import(&self, a: &Value) -> R {
        let _one = lock(&self.file_lock);
        if self.file.exists() {
            return Err("this PC has a wallet already".into());
        }
        let raw = arg_str(a, "text")?;
        if raw.len() > 64 * 1024 {
            return Err("this is not a key file: it is far too big".into());
        }
        let text = Zeroizing::new(raw.to_string());
        if !keyfile::read_head(&text)?.protected {
            return Err("this copy has no password, so it is not kept: bring the wallet back with its 24 words".into());
        }
        let pw = secret_arg(a, "password", "password")?.ok_or("type the copy's password")?;
        let (head, keys) = keyfile::open(&text, Some(pw.as_bytes()))?;
        if head.net != self.cfg.net {
            return Err(format!("this key file is for {}, and this wallet runs {}", head.net, self.cfg.net));
        }
        if self.kept_address().is_some_and(|k| k != keys.address()) {
            return Err(KEY_FILE_GONE.into());
        }
        let clean = Zeroizing::new(keyfile::seal(&keys, &head.net, Some(pw.as_bytes()))?);
        match keyfile::open(&clean, Some(pw.as_bytes())) {
            Ok((_, k)) if k.addr == keys.addr && k.words().as_str() == keys.words().as_str() => {}
            _ => return Err("the key file did not open again once sealed: nothing was kept".into()),
        }
        make_data_dir(&self.cfg.data)?;
        keyfile::write_new(&self.file, &clean)?;
        let mut warnings = vec![];
        if keys.has_passphrase() {
            warnings.push(PASSPHRASE_WARNING);
        }
        let address = keys.address();
        self.opened(Arc::new(keys), clean);
        Ok(json!({"address": address, "warnings": warnings}))
    }

    fn words(&self, a: &Value) -> R {
        let keys = self.keys()?;
        let text = self.key_text()?;
        let head = keyfile::read_head(&text)?;
        if head.protected {
            // the words are shown only after the password is typed again
            let pw = secret_arg(a, "password", "password")?.ok_or("type the wallet's password to see the words")?;
            keyfile::open(&text, Some(pw.as_bytes()))?;
        }
        Ok(
            json!({"words": keys.words().as_str(), "passphrase": keys.has_passphrase(),
                  "warnings": if keys.has_passphrase() { vec![PASSPHRASE_WARNING] } else { vec![] }}),
        )
    }

    fn balance(&self) -> R {
        let keys = self.keys()?;
        let c = self.client()?;
        let st = c.status()?;
        let sends = self.open_sends(&keys.addr);
        let acc = c.account(&keys.addr)?;
        let coin = self.p.coin;
        let sum = |k: &str, f: &str| -> u64 {
            acc.raw
                .get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .take(10_000)
                        .filter_map(|x| x.get(f)?.as_str()?.parse::<u64>().ok())
                        .fold(0u64, u64::saturating_add)
                })
                .unwrap_or(0)
        };
        let spendable = acc.balance.saturating_sub(unpaid(&sends, acc.nonce));
        Ok(
            json!({"balance_base": acc.balance.to_string(), "balance_goose": send::show_amount(acc.balance, coin),
                  "spendable_goose": send::show_amount(spendable, coin),
                  "held_goose": send::show_amount(income::vault_held(&acc.raw, height_of(&st), self.p.vault_drip_blocks), coin),
                  "dripping_goose": send::show_amount(sum("vesting", "left"), coin),
                  "nonce": acc.nonce.to_string(), "height": json!(height_of(&st)),
                  "source": self.source()}),
        )
    }

    /// The sends still open: the number of each, and its amount and fee together. One in a block counts while its
    /// signed bytes are kept and the block is not [`tracker::DEEP`] blocks down: a node that is behind that block
    /// still gives the balance and the number from before it. (An older pool never says that a block was replaced:
    /// without the limit, a send lost that way would hold back every later one for ever.) Taken before the node is
    /// asked for the balance, so that a send which lands in between is in the one or the other (see `unpaid`).
    /// Only the sends of `me`, the open wallet.
    fn open_sends(&self, me: &goose_rules::hash::Addr) -> Vec<(u64, u64)> {
        let i = lock(&self.inner);
        let tip = i.height.unwrap_or(0);
        let open = |x: &&Item| match x.status {
            Status::InBlock(at) => x.raw.is_some() && tip.saturating_sub(at) < tracker::DEEP,
            _ => x.status.is_pending(),
        };
        (i.activity.items.iter().filter(|x| x.sent_by(me)).filter(open))
            .filter_map(|x| Some((x.nonce?, x.amount.saturating_add(x.fee))))
            .collect()
    }

    /// A send of `me` to `to` was refused, and a new one with the number `next` could be mined beside it, as their
    /// numbers differ: a refusal is only the node's word, and its signed bytes are out. They are kept until a send to
    /// `to` with a higher number is made (`send`).
    fn refused_may_land(&self, me: &goose_rules::hash::Addr, next: u64, to: &str) -> bool {
        let theirs = |x: &&Item| x.may_land() && x.sent_by(me) && x.other.as_deref() == Some(to);
        lock(&self.inner).activity.items.iter().filter(theirs).any(|x| x.nonce.is_some_and(|n| n != next))
    }

    /// A signed message (node/docs/SIGNED-MESSAGES.md): proof that this wallet holds its address.
    /// Nothing is sent anywhere; the screen shows the proof to copy.
    fn message_sign(&self, a: &Value) -> R {
        let text = arg_str(a, "text")?;
        let keys = self.keys()?;
        let proof = goose_wallet::message::sign(&keys, text)?;
        Ok(json!({"address": keys.address(), "message": text, "proof": proof}))
    }

    /// Checks someone's signed message. Needs no wallet and nothing from the network.
    fn message_verify(&self, a: &Value) -> R {
        let proof = arg_str(a, "proof")?;
        if proof.len() > 64 * 1024 {
            return Err("this is too long to be a signed message".into());
        }
        let v = goose_wallet::message::verify(proof)?;
        let mine = lock(&self.inner).keys.as_ref().map(|k| k.addr == v.addr);
        Ok(json!({"address": v.address, "message": v.message, "mine": mine.unwrap_or(false)}))
    }

    /// Adds an address to the address book, or (with `was`) changes an entry. The address is checked the way a send
    /// checks it (goose1 spelling, typo check) and written in its canonical form; the book never refuses a valid
    /// address, the burn and the goose pool's own included.
    fn contacts_save(&self, a: &Value) -> R {
        let name = arg_str(a, "name")?;
        let checked = self.check_address(&json!({"to": arg_str(a, "address")?}))?;
        let address = checked["address"].as_str().ok_or("this address cannot be saved")?.to_string();
        let was = a.get("was").and_then(Value::as_str);
        let mut i = lock(&self.inner);
        let (mut book, whole) = self.contacts_base(&i)?;
        book.put(name, &address, was)?;
        self.contacts_write(&mut i, book, whole)
    }

    fn contacts_delete(&self, a: &Value) -> R {
        let address = arg_str(a, "address")?;
        let mut i = lock(&self.inner);
        let (mut book, whole) = self.contacts_base(&i)?;
        book.remove(address)?;
        self.contacts_write(&mut i, book, whole)
    }

    /// The book a change starts from (see `Book::base`), from a fresh read of the file.
    fn contacts_base(&self, i: &Inner) -> Result<(crate::contacts::Book, bool), String> {
        Ok(crate::contacts::Book::base(&i.contacts, crate::contacts::Book::read(&self.cfg.data)?))
    }

    /// The address book as the file holds it now. A file that cannot be read at this moment, or was cut or removed,
    /// shows what the last good read gave (plus what could still be read); the next call reads it again, so a file
    /// that was held only for a moment needs no restart.
    fn contacts_list(&self) -> R {
        let mut i = lock(&self.inner);
        if let Ok((book, _)) = self.contacts_base(&i) {
            i.contacts = book;
        }
        Ok(json!({"contacts": i.contacts.to_json()}))
    }

    /// Saves a changed book. A file that held more than the book (damaged, or lines left out) is copied aside
    /// first; if the copy fails nothing is written.
    fn contacts_write(&self, i: &mut Inner, book: crate::contacts::Book, whole: bool) -> R {
        if !whole {
            crate::contacts::Book::keep_copy(&self.cfg.data)?;
        }
        book.save(&self.cfg.data)?;
        i.contacts = book;
        Ok(json!({"contacts": i.contacts.to_json()}))
    }

    fn check_address(&self, a: &Value) -> R {
        let to = arg_str(a, "to")?.trim();
        // goose1 only: the hex form has no checksum, so a typo in it would send to a wrong address
        if !to.to_ascii_lowercase().starts_with("goose1") {
            return Err("a GOOSE address starts with goose1".into());
        }
        let x = addr::decode(to).ok_or_else(|| {
            if to.starts_with("goose1") {
                "this address has a typo: check it letter by letter".to_string()
            } else {
                "a GOOSE address starts with goose1".to_string()
            }
        })?;
        // the chain takes sends to the burn and the pool address (the rules refuse the other reserved
        // ones): the wallet warns and lets the person decide, it never refuses a valid address
        let reserved = reserved_name(&x);
        if goose_rules::hash::is_reserved(&x) && reserved.is_none() {
            return Err("this is a reserved address that the chain does not take".into());
        }
        // the wallet's own address: the chain refuses a send to its sender (E_TX_ADDR), so `quote` stops it
        let own = lock(&self.inner).keys.as_ref().is_some_and(|k| k.addr == x);
        Ok(json!({"address": addr::encode(&x), "own": own, "reserved": reserved,
                  "reserved_warning": reserved.map(reserved_warning)}))
    }

    fn quote(&self, a: &Value) -> Result<(Value, [u8; 32], u64, u64), String> {
        self.keys()?;
        let checked = self.check_address(a)?;
        if checked["own"] == true {
            return Err(OWN_ADDRESS.into());
        }
        let reserved = checked["reserved"].clone();
        let reserved_warning = checked["reserved_warning"].clone();
        let to = addr::decode(checked["address"].as_str().unwrap()).unwrap();
        let coin = self.p.coin;
        let amount = send::parse_amount(arg_str(a, "amount")?, coin)?;
        let fee = match a.get("fee") {
            None | Some(Value::Null) => self.p.min_fee,
            Some(Value::String(f)) if f.is_empty() => self.p.min_fee,
            Some(Value::String(f)) => send::parse_amount(f, coin)?,
            // a number is not taken: it would lose digits, and a fee nobody sees is no fee to guess at
            Some(_) => return Err("fee is text, like \"0.01\"".into()),
        };
        let keys = self.keys()?;
        if let Some(rv) = a.get("review_id") {
            if !rv.is_null() {
                let rid = rv
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 128)
                    .ok_or("review_id must be a non-empty string")?;
                self.faucet.check_draft(rid, &keys.address(), &to, amount)?;
            }
        }
        let c = self.client()?;
        let sends = self.open_sends(&keys.addr);
        let q = c.quote(&keys.addr, amount, fee)?;
        let total = amount.checked_add(fee).ok_or("too large")?;
        let mut enough = q.get("enough") == Some(&Value::Bool(true));
        let mut code = node_word(q.get("code"));
        // the node quotes from the balance alone, and then refuses a send that the sends before it leave no
        // GOOSE for: say so here, before the person confirms it
        let mut maybe_paid = false;
        let to_text = addr::encode(&to);
        if enough && (!sends.is_empty() || self.refused_may_land(&keys.addr, u64::MAX, &to_text)) {
            let acc = c.account(&keys.addr)?;
            if unpaid(&sends, acc.nonce).saturating_add(total) > acc.balance {
                enough = false;
                code = "E_TX_FUNDS".into();
            }
            maybe_paid = self.refused_may_land(&keys.addr, next_nonce(&sends, acc.nonce), &to_text);
        }
        let why = if enough { Value::Null } else { Value::from(refusal_words(&code)) };
        let fee_high = fee > self.p.min_fee.saturating_mul(FEE_HIGH_TIMES);
        Ok((
            json!({"to": addr::encode(&to), "amount_goose": send::show_amount(amount, coin),
                   "fee_goose": send::show_amount(fee, coin), "total_goose": send::show_amount(total, coin),
                   "enough": enough, "why": why, "fee_high": fee_high,
                   "reserved": reserved, "reserved_warning": reserved_warning,
                   "maybe_paid": maybe_paid.then_some(MAYBE_PAID)}),
            to,
            amount,
            fee,
        ))
    }

    fn quote_intent(&self, a: &Value) -> R {
        let sender = self.keys()?.addr;
        let (mut quote, to, amount, fee) = self.quote(a)?;
        let random = goose_wallet::keys::random32()?;
        let token = goose_rules::codec::to_hex(&random[..16]);
        let id = format!("{}{token}", goose_rules::codec::to_hex(&sender));
        let mut i = lock(&self.inner);
        if !i.keys.as_ref().is_some_and(|keys| keys.addr == sender) {
            return Err(REVIEW_SEND_AGAIN.into());
        }
        if i.send_quotes.len() == SEND_QUOTE_MAX {
            i.send_quotes.pop_front();
        }
        quote["intent_id"] = token.into();
        i.send_quotes.push_back((id, SendQuote::new(sender, to, amount, fee, a)));
        Ok(quote)
    }

    fn send(&self, a: &Value) -> R {
        let _one = lock(&self.sending);
        let intent = match a.get("intent_id") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let id = v.as_str()
                    .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or("invalid payment intent")?;
                let sender = self.keys()?.addr;
                let intent = format!("{}{}", goose_rules::codec::to_hex(&sender), id.to_ascii_lowercase());
                let i = lock(&self.inner);
                if let Some(item) = i.activity.items.iter().find(|item| item.send_intents.contains(&intent)) {
                    let warnings = match &item.status {
                        Status::Refused(code) => {
                            vec![format!("the node did not take this send: {}", refusal_words(code))]
                        }
                        _ => vec![],
                    };
                    return Ok(json!({"id": item.id, "amount_goose": send::show_amount(item.amount, self.p.coin),
                                     "status": item.status.text(), "warnings": warnings}));
                }
                let (_, quote) = i.send_quotes.iter().find(|(id, _)| *id == intent).ok_or(REVIEW_SEND_AGAIN)?;
                Some((intent, quote.clone()))
            }
        };
        let (mut v, to, amount, fee) = self.quote(a)?;
        if v["enough"] != Value::Bool(true) {
            return Err(v["why"].as_str().unwrap_or("this send would be refused").to_string());
        }
        if v["fee_high"] == Value::Bool(true) && a.get("fee_high_ok") != Some(&Value::Bool(true)) {
            return Err(format!(
                "the fee is over {FEE_HIGH_TIMES} times the smallest fee: confirm it to send"
            ));
        }
        if let Some(name) = v["reserved"].as_str() {
            if a.get("reserved_ok") != Some(&Value::Bool(true)) {
                return Err(format!("{} Confirm it to send.", reserved_warning(name)));
            }
        }
        let keys = self.keys()?;
        if intent.as_ref().is_some_and(|(_, quote)| *quote != SendQuote::new(keys.addr, to, amount, fee, a)) {
            return Err(REVIEW_SEND_AGAIN.into());
        }
        let c = self.client()?;
        // before the account: a node that catches up in between then gives the newer number (`lower`, below)
        let st = c.status()?;
        let acc = c.account(&keys.addr)?;
        // a send still open holds the next nonce: count it
        let nonce = {
            let mut waiting = self.open_sends(&keys.addr);
            waiting.retain(|(n, _)| *n >= acc.nonce);
            if waiting.len() >= ON_ITS_WAY_MAX {
                return Err(format!(
                    "{ON_ITS_WAY_MAX} sends are on their way: wait for one to land"
                ));
            }
            // a nonce near the top of the range is not one a real account reaches: an answer not to trust
            if acc.nonce > NONCE_BELIEVABLE {
                return Err("the node's answer for this wallet is not believable: send nothing through it".into());
            }
            next_nonce(&waiting, acc.nonce)
        };
        let to_text = addr::encode(&to);
        if self.refused_may_land(&keys.addr, nonce, &to_text) && a.get("again_ok") != Some(&Value::Bool(true)) {
            return Err(format!("{MAYBE_PAID} Go back to confirm it."));
        }
        // the number is lower than the last look saw: a node that has not come as far as that look does not show a send of
        // this wallet that has used it, and one made with it could never land. At the tip the number is free again (the
        // block that used it was replaced)
        let lower = {
            let i = lock(&self.inner);
            i.activity.seen.as_ref().is_some_and(|s| s.addr == addr::encode(&keys.addr) && nonce < s.nonce)
        };
        if lower && self.behind_last_look(&lock(&self.inner).activity, &keys.addr, &st) {
            return Err(NODE_CATCHING_UP.into());
        }
        // this send's number is above the account's: sends of this wallet are still waiting before it
        let behind_earlier = nonce > acc.nonce;
        // Revalidate and exclusively reserve any faucet draft immediately before signing so that
        // expiry/grace updates, concurrent cancellation, or a crash after Activity save cannot
        // permit a stale or duplicate rocket payment.
        let reservation = match a.get("review_id") {
            None | Some(Value::Null) => None,
            Some(rv) => {
                let rid = rv
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 128)
                    .ok_or("review_id must be a non-empty string")?;
                Some(self.faucet.reserve_draft(rid, &keys.address(), &to, amount)?)
            }
        };
        let faucet_invoice = reservation
            .as_ref()
            .and_then(|r| r.invoice_id().map(str::to_string));
        let faucet_invoice_expires_at = reservation
            .as_ref()
            .and_then(|r| r.invoice_expires_at());
        if faucet_invoice.is_some() && behind_earlier {
            return Err(
                "wait for your earlier pending send to land before paying for a rocket order"
                    .into(),
            );
        }
        if faucet_invoice.is_some() && self.full().is_none() {
            let eyes = tracker::Eyes {
                client: &c,
                local: None,
                p: &self.p,
            };
            if matches!(
                eyes.ask(&"00".repeat(32), height_of(&st).unwrap_or(0)),
                Err(tracker::Fail::NoCall)
            ) {
                return Err(
                    "this pool cannot verify rocket payments: switch to a newer pool or use your own node"
                        .into(),
                );
            }
        }
        let (txid, raw) = send::build_send(&self.p, &keys, to, amount, fee, nonce)?;
        let id = goose_rules::codec::to_hex(&txid);
        let has_intent = intent.is_some();
        // written down BEFORE it goes out: if the answer is lost, the send is still known (and offered
        // again), so the person is never led to send the same GOOSE twice
        let was = {
            let mut i = lock(&self.inner);
            let was = i.activity.items.clone();
            // the person was asked about the refused sends to the same address with a lower number: not again. One with
            // this number cannot land beside this send, but it can beside the next one
            for x in i.activity.items.iter_mut().filter(|x| x.may_land() && x.sent_by(&keys.addr)) {
                if x.nonce.is_some_and(|n| n < nonce) && x.other.as_deref() == Some(to_text.as_str()) {
                    x.raw = None;
                }
            }
            // a refused send made again with the same number is the same send
            let mut send_intents = Vec::new();
            let mut offer_tip = height_of(&st);
            i.activity.items.retain_mut(|x| {
                if x.id.as_deref() == Some(id.as_str()) {
                    send_intents.append(&mut x.send_intents);
                    offer_tip = x.offer_tip;
                    false
                } else {
                    true
                }
            });
            send_intents.extend(intent.as_ref().map(|(intent, _)| intent.clone()));
            i.activity.push(Item {
                kind: "sent".into(),
                amount,
                fee,
                other: Some(addr::encode(&to)),
                id: Some(id.clone()),
                nonce: Some(nonce),
                height: None,
                time: now(),
                status: Status::OnItsWay,
                raw: Some(goose_rules::codec::to_hex(&raw)),
                absorbed: false,
                send_intents,
                faucet_sender: faucet_invoice.as_ref().map(|_| goose_rules::codec::to_hex(&keys.addr)),
                faucet_invoice,
                faucet_invoice_expires_at,
                refusal_check: None,
                offer_tip,
            });
            if let Err(e) = i.activity.save(&self.cfg.data) {
                // an error means it was not sent: the send must not stay "on its way" in memory, or the
                // minute's re-offer would post it after the person was told it failed
                i.activity.take_back(was, &id);
                return Err(e);
            }
            if let Some((intent, _)) = intent {
                i.send_quotes.retain(|(id, _)| id != &intent);
            }
            i.foreground_offer = Some(ForegroundOffer { id: id.clone(), superseded: false });
            was
        };
        let mut warnings = vec![];
        if faucet_invoice_expires_at.is_some_and(|exp| now() >= exp) {
            let mut i = lock(&self.inner);
            i.foreground_offer = None;
            i.activity.take_back(was, &id);
            let save_failed = i.activity.save(&self.cfg.data).is_err();
            drop(i);
            if save_failed {
                if let Some(res) = reservation {
                    res.commit(&id, amount);
                }
            }
            return Err("This invoice has expired. Do not pay it.".into());
        }
        let reply = c.post_tx(&raw);
        let mut i = lock(&self.inner);
        let superseded = i.foreground_offer.take().is_some_and(|offer| offer.superseded);
        let landed = i.activity.items.iter().find_map(|item| match item.status {
            Status::InBlock(height) if item.id.as_deref() == Some(id.as_str()) => Some(height),
            _ => None,
        });
        let reply = if superseded { SendReply::Unclear }
            else { reply.as_ref().map_or(SendReply::Unclear, |reply| send_reply(reply, &id)) };
        match (landed, reply) {
            (Some(_), _) | (None, SendReply::Accepted) => {}
            (None, SendReply::Refused("E_TX_NONCE")) if behind_earlier => {
                // the number is right: an earlier send of this wallet has not reached the node yet (a lost or
                // rate-limited answer), so the node cannot place this one. It stays saved and is offered again
                // every minute, right behind the earlier one: it is not dropped, and not sent twice.
                warnings.push(
                    "An earlier send has not reached the node yet. This one is saved and goes out right behind it; \
                     do not send it again."
                        .to_string(),
                );
            }
            (None, SendReply::Refused(code)) => {
                // the node said no: the send is not on its way, by its word alone (see `refused_may_land`).
                // Dropping `reservation` releases the invoice lock once the Activity update succeeds, unless
                // the refusal was over the nonce (where the tx may still have landed) or saving failed.
                let refused_status = Status::Refused(code.to_string());
                let keep_invoice_locked = refused_status.refused_over_number();
                for x in i.activity.items.iter_mut().filter(|x| x.id.as_deref() == Some(id.as_str())) {
                    x.status = refused_status.clone();
                }
                let save_failed = i.activity.save(&self.cfg.data).is_err();
                drop(i);
                if save_failed || keep_invoice_locked {
                    if let Some(res) = reservation {
                        res.commit(&id, amount);
                    }
                }
                let warning = format!("the node did not take this send: {}", refusal_words(code));
                if !has_intent {
                    return Err(warning);
                }
                v["id"] = id.into();
                v["status"] = refused_status.text().into();
                v["warnings"] = json!([warning]);
                return Ok(v);
            }
            (None, SendReply::Unclear) => warnings.push(
                "The node did not answer. The send is saved and offered again every minute; do not send it again."
                    .to_string(),
            ),
        }
        drop(i);
        if let Some(res) = reservation {
            res.commit(&id, amount);
        }
        v["id"] = Value::from(id);
        v["status"] = landed.map_or(Status::OnItsWay, Status::InBlock).text().into();
        v["warnings"] = json!(warnings);
        Ok(v)
    }

    fn activity(&self) -> R {
        let me = self.keys()?.address();
        let coin = self.p.coin;
        let i = lock(&self.inner);
        let items: Vec<Value> = i
            .activity
            .items
            .iter()
            .rev()
            .map(|x| {
                json!({"kind": x.kind, "amount_goose": send::show_amount(x.amount, coin),
                       "fee_goose": send::show_amount(x.fee, coin), "other": x.other, "id": x.id,
                       "height": x.height, "time": x.time, "status": x.status.text()})
            })
            .collect();
        let mut notice: Vec<&str> = [&self.save_note, &i.activity.notice].into_iter().flatten().map(String::as_str).collect();
        if i.activity.unsaved {
            notice.push("Activity changes could not be saved. The wallet will try again.");
        }
        let totals = i.activity.totals_at(&me, crate::store::today(now())).map(|(since, [today, week, all])| {
            let amounts = |[mining, pool, vault]: [u64; 3]| json!({
                "mining": send::show_amount(mining, coin), "pool": send::show_amount(pool, coin),
                "vault": send::show_amount(vault, coin),
            });
            json!({"since": since, "today": amounts(today), "week": amounts(week), "all": amounts(all)})
        });
        Ok(json!({"items": items, "notice": (!notice.is_empty()).then(|| notice.join(" ")), "totals": totals}))
    }

    // ------------------------------------------------------------------ mining
    fn mode(&self) -> &'static str {
        match self.edition() {
            Edition::Mini => "pool",
            Edition::Full if lock(&self.inner).pool_url().is_empty() => "alone",
            Edition::Full => "pool",
        }
    }

    /// A sign-in for the pool, signed by the wallet (the node never signs), and when it ends.
    fn signin(&self, keys: &Keys) -> Result<(Value, u64), String> {
        let name = {
            let i = lock(&self.inner);
            i.pool_name.clone()
        };
        let builtin = pool_switch::builtin_name(&self.cfg.net, lock(&self.inner).pool_url());
        let name = match name {
            Some(n) => n,
            // the built-in pool's name is known (its backup takes sign-ins for it too): a start while the
            // main pool is down still signs in, and mining moves to the backup
            None if builtin.is_some() => {
                let n = builtin.unwrap_or_default().to_string();
                lock(&self.inner).pool_name = Some(n.clone());
                n
            }
            None => {
                let pool = lock(&self.inner).pool_url().to_string();
                let r = NodeClient::new(&pool, &self.p)?.call("GET", "/pool/info", None)?;
                let n = r
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|n| goose_node::mine::pool::pool_name_ok(n))
                    .ok_or("the pool did not say its name")?
                    .to_string();
                // the sign-in names the pool it is for: only the pool at this address (a node there
                // cannot get a sign-in for another pool); tests on one machine name theirs freely
                let host = pool
                    .split_once("://")
                    .map_or(pool.as_str(), |(_, r)| r)
                    .split(['/', ':'])
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if n != host && !self.cfg.allow_private_peers {
                    return Err(format!("the pool at {host} calls itself {n}: no sign-in for it"));
                }
                lock(&self.inner).pool_name = Some(n.clone());
                n
            }
        };
        let until = now() + SIGNIN_HOURS * 3600;
        Ok((signin::sign_in(&self.p, keys, &name, until)?, until))
    }

    fn apply_mining(&self, on: bool, threads: Option<usize>) -> Result<(), String> {
        let _gate = lock(&self.mining_gate);
        self.apply_mining_gated(on, threads)
    }

    fn apply_mining_gated(&self, on: bool, threads: Option<usize>) -> Result<(), String> {
        if !on {
            // mining off (also by the lock, when the tick does not run): the next start begins at the main pool
            let mut i = lock(&self.inner);
            i.pool_switch = pool_switch::Switch::default();
            i.pool_health.set_backup(false);
            i.pool_health.clear_backup_attempts();
            i.pool_health.main_was_quiet = false;
            if i.settings.own_node {
                i.pool_health.reset(); // an old warning does not come back with the next start
            }
        }
        let keys = self.keys()?;
        if on {
            self.settings_known()?;
        }
        let threads = {
            let mut i = lock(&self.inner);
            if let Some(t) = threads {
                i.settings.threads = t.clamp(1, max_threads());
                let _ = i.settings.save(&self.cfg.data);
            }
            i.settings.threads
        };
        if on && self.node_down() {
            // mining is on and waits, as it does for the chain: it starts with the node (`switch`, `node_again`)
            lock(&self.inner).mining_on = true;
            return Ok(());
        }
        let pool_url = self.mining_pool_url();
        let (signin, until) = if on && self.mode() == "pool" {
            self.pool_url_ok(&pool_url)?;
            let (s, until) = self.signin(&keys)?;
            (Some(s), until)
        } else {
            (None, 0)
        };
        lock(&self.inner).mining_on = on;
        if let Some(f) = self.full() {
            let pool = match &signin {
                Some(s) => Some((
                    pool_url.clone(),
                    read_hello(s.as_object().unwrap()).map_err(|e| e.detail)?,
                )),
                None => None,
            };
            if let Err(e) = f.set_mining(on, threads, keys.addr, pool) {
                lock(&self.inner).signin_until = 0; // the node may not have it: the next tick brings another
                return Err(e);
            }
        }
        if let Some(l) = self.light() {
            l.set(crate::light::Want {
                on,
                threads,
                url: pool_url.clone(),
                signin,
            });
        }
        // only now, and only here: any other sign-in (a bug report's) says nothing about the miner's
        let mut i = lock(&self.inner);
        i.signin_until = until;
        let backup = pool_switch::backup_of(&self.cfg.net, i.pool_url());
        i.pool_health.set_backup(on && backup == Some(pool_url.as_str()));
        Ok(())
    }

    fn mining_status(&self) -> R {
        let (threads, on) = {
            let i = lock(&self.inner);
            (i.settings.threads, i.mining_on)
        };
        let mode = self.mode();
        let pool = if mode == "pool" {
            // on the backup the Mine tab names it (a host name: no words to translate)
            let url = self.mining_pool_url();
            if pool_switch::builtin_name(&self.cfg.net, &url).is_some() {
                url.trim_end_matches('/').strip_prefix("https://").map(str::to_string)
            } else {
                lock(&self.inner).pool_name.clone()
            }
        } else {
            None
        };
        let (huge_pages, huge_pages_advice) = goose_node::mine::rx::huge_pages();
        let mut v = json!({"on": on, "threads": threads, "max_threads": max_threads(), "mode": mode, "pool": pool,
                           "hashrate": 0, "shares": 0, "blocks": 0,
                           "state": if on { "waiting for the chain" } else { "stopped" },
                           "huge_pages": huge_pages, "huge_pages_advice": huge_pages_advice});
        if let Some(f) = self.full() {
            let d = f.status();
            let mining = d.get("mining") == Some(&Value::Bool(true));
            v["hashrate"] = json!(d
                .get("hashrate")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0));
            if let Some(m) = d.get("member") {
                v["shares"] = m.get("accepted").cloned().unwrap_or(json!(0));
                v["blocks"] = m.get("blocks").cloned().unwrap_or(json!(0));
            }
            // alone on its own node there is no pool member: the node counts the blocks it found itself
            if let Some(n) = d.get("solo").and_then(|s| s.get("blocks")) {
                v["blocks"] = n.clone();
            }
            v["state"] = Value::from(if !on {
                "stopped"
            } else if !f.synced() {
                "waiting for the chain"
            } else if mining {
                "mining"
            } else if mode == "pool" {
                "pool not answering"
            } else {
                "waiting for the chain"
            });
        }
        if let Some(l) = self.light() {
            let s = l.seen();
            v["hashrate"] = json!(l.miner.hashrate() as u64);
            v["shares"] = json!(s.shares);
            v["blocks"] = json!(s.blocks);
            v["state"] = Value::from(if on { s.state } else { "stopped" });
        }
        Ok(v)
    }

    /// GPU science is on and not paused: a science account is paid only in blocks its own wallet helps mine, so the
    /// wallet then mines with at least one CPU thread and refuses to stop it.
    /// Not while the schedule's Rest holds science: mining rests with it.
    fn science_needs_cpu(&self) -> bool {
        if self.science_availability.disabled_reason().is_some() {
            return false;
        }
        let on = {
            let i = lock(&self.inner);
            i.settings.gpu_on && i.settings.paused_until == 0
        };
        on && !matches!(self.schedule_now(), Some((crate::schedule::Level::Rest, _)))
    }

    /// The person's own instruction after a crash: what waited for it acts again (#158, `Settings::mining_waits`).
    fn end_mining_wait(&self) {
        let mut i = lock(&self.inner);
        if i.settings.mining_waits {
            i.settings.mining_waits = false;
            let _ = i.settings.save(&self.cfg.data);
        }
    }

    fn mining_set(&self, a: &Value) -> R {
        let on = a.get("on").and_then(Value::as_bool).ok_or("on is true or false")?;
        // only a real stop is refused: with mining already off (a start that failed, the pool down) the thread
        // dial still sends on=false and its threads are kept
        let mining_now = lock(&self.inner).mining_on;
        if !on && mining_now && self.science_needs_cpu() {
            return Err("Mining stays on while GPU science is on: your science is paid only in blocks this wallet helps \
                        mine (one CPU thread is enough). Switch science off or pause it first.".into());
        }
        lock(&self.inner).schedule_retry = 0; // the person's own start or stop wins over the schedule's retry
        let threads = match a.get("threads") {
            None | Some(Value::Null) => None,
            Some(t) => Some(
                t.as_u64()
                    .filter(|&t| t >= 1)
                    .ok_or("threads is a whole number, at least 1")? as usize,
            ),
        };
        if on {
            self.end_mining_wait(); // the person's own start, whether or not the pool answers
        }
        self.apply_mining(on, threads)?;
        lock(&self.inner).rest_stopped = false; // the person's own start or stop: the end of Rest gives nothing back
        self.mining_status()
    }

    // ------------------------------------------------------------------ the chain
    fn chain_status(&self) -> R {
        let (edition, full) = self.engine_now();
        if edition == Edition::Full && full.is_none() {
            let height = lock(&self.inner).height; // the last one it told, if any
            return Ok(json!({"height": height, "synced": false, "peers": 0, "source": "your node",
                "block_seconds": self.p.block_time, "tip_time": null, "trouble": self.trouble()}));
        }
        let st = self.client()?.status()?;
        let height = json!(height_of(&st));
        let (peers, synced, source) = match &full {
            Some(f) => (json!(f.peers()), f.synced(), "your node".to_string()),
            None => (Value::Null, true, self.mining_pool_url()),
        };
        let trouble = if full.is_some() { self.trouble() } else { Value::Null };
        Ok(
            json!({"height": height, "synced": synced, "peers": peers, "source": source,
                  "block_seconds": self.p.block_time, "tip_time": tip_time(&st), "trouble": trouble}),
        )
    }

    // ------------------------------------------------------------------ the explorer (read only)
    /// One block from the node, by a query (`height=N` or `id=hex`): `(id, bytes, confirmations)`, or None when
    /// the node has no such block on its chain.
    /// The node's word is checked: the id must be the hash of the block's own header, and the block must be at
    /// the height asked for (`height`) or have the id asked for (`want_id`).
    fn read_block(
        &self,
        client: &NodeClient,
        query: &str,
        height: Option<u64>,
        want_id: Option<&str>,
    ) -> Result<Option<(String, Vec<u8>, u64)>, String> {
        match client.call("GET", &format!("/api/block?{query}"), None) {
            Ok(o) => {
                let id = o.get("id").and_then(Value::as_str).ok_or("the node's answer has no block id")?;
                let hex = o.get("block").and_then(Value::as_str).ok_or("the node's answer has no block")?;
                let bytes = goose_rules::codec::from_hex(hex).map_err(|_| "the node's block is not hex".to_string())?;
                if bytes.len() < goose_rules::codec::HEADER_LEN {
                    return Err("the node's block is too short".into());
                }
                let own_id = goose_rules::codec::to_hex(&goose_rules::codec::block_id(
                    &self.p,
                    &bytes[..goose_rules::codec::HEADER_LEN],
                ));
                if own_id != id.to_ascii_lowercase() || want_id.is_some_and(|w| w != own_id) {
                    return Err("the node gave a block that is not the one asked for".into());
                }
                // the height and the body are the node's word too: both are checked against the header
                crate::explorer::read(&self.p, &bytes, height)?;
                Ok(Some((own_id, bytes, num_text(o.get("confirmations")))))
            }
            Err(e) if e.contains("not_found") => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `chain.blocks`: the newest blocks first, `count` of them (1 to 20, default 10), below `before` when given.
    fn chain_blocks(&self, a: &Value) -> R {
        let count = match a.get("count") {
            None | Some(Value::Null) => 10,
            Some(v) => v.as_u64().filter(|c| (1..=crate::explorer::MAX_BLOCKS).contains(c)).ok_or_else(|| {
                format!("count is a whole number from 1 to {}", crate::explorer::MAX_BLOCKS)
            })?,
        };
        let client = self.client()?;
        let top = match a.get("before") {
            None | Some(Value::Null) => height_of(&client.status()?).ok_or("the node did not give its height")?,
            Some(v) => v
                .as_u64()
                .and_then(|b| b.checked_sub(1))
                .ok_or("before is a height above 0: the blocks under it are listed")?,
        };
        let mut blocks = vec![];
        for h in (top.saturating_sub(count - 1)..=top).rev() {
            if h == self.p.genesis_height {
                blocks.push(crate::explorer::genesis(&self.p, false));
                break;
            }
            match self.read_block(&client, &format!("height={h}"), Some(h), None)? {
                Some((id, bytes, _)) => blocks.push(crate::explorer::summary(&self.p, &id, &bytes)?),
                None => break,
            }
        }
        let next = blocks.last().and_then(|b| b["height"].as_u64()).filter(|h| *h > 0);
        Ok(json!({"blocks": blocks, "next_before": next}))
    }

    /// `chain.block`: one block with its sends, by `height` or by `id`.
    fn chain_block(&self, a: &Value) -> R {
        let (q, height, want) = match (a.get("height"), a.get("id")) {
            (Some(h), None) | (Some(h), Some(Value::Null)) if !h.is_null() => {
                let h = h.as_u64().ok_or("height is a whole number")?;
                (format!("height={h}"), Some(h), None)
            }
            (None, Some(i)) | (Some(Value::Null), Some(i)) => {
                let i = hex_id(i)?;
                (format!("id={i}"), None, Some(i))
            }
            _ => return Err("give the height or the id of the block".into()),
        };
        if height == Some(self.p.genesis_height)
            || want.as_deref() == Some(goose_rules::codec::to_hex(&self.p.chain_id()).as_str())
        {
            return Ok(crate::explorer::genesis(&self.p, true));
        }
        let client = self.client()?;
        let (id, bytes, conf) = self.read_block(&client, &q, height, want.as_deref())?.ok_or("No such block on the chain.")?;
        crate::explorer::detail(&self.p, &id, &bytes, conf)
    }

    /// `chain.tx`: one send by its `id`: `status` "mined" (with its block), "waiting" or "unknown".
    fn chain_tx(&self, a: &Value) -> R {
        let id = hex_id(a.get("id").ok_or("id is missing")?)?;
        let client = self.client()?;
        let o = client.call("GET", &format!("/api/tx?id={id}"), None)?;
        match o.get("status").and_then(Value::as_str) {
            Some("mined") => {
                let bid = o.get("block").and_then(Value::as_str).ok_or("the node's answer has no block")?;
                let conf = num_text(o.get("confirmations"));
                let bid = hex_id(&json!(bid))?;
                let (bid, bytes, _) = self
                    .read_block(&client, &format!("id={bid}"), None, Some(&bid))?
                    .ok_or("the block of this send is no longer on the chain")?;
                let mut v = crate::explorer::find_tx(&self.p, &bid, &bytes, &id, conf)?;
                v["status"] = json!("mined");
                Ok(v)
            }
            Some("waiting") => Ok(json!({"id": id, "status": "waiting"})),
            _ => Ok(json!({"id": id, "status": "unknown"})),
        }
    }

    /// `chain.address`: what an address holds, and its sends, newest first: those in the blocks under `before` that
    /// the node's `/api/history` names, each block read and checked as `chain.block` does. A page ends with the
    /// block that fills it, or after [`ADDRESS_PAGE`] blocks.
    ///
    /// [`ADDRESS_PAGE`]: crate::explorer::ADDRESS_PAGE
    fn chain_address(&self, a: &Value) -> R {
        let who = goose1(arg_str(a, "addr")?)?;
        let before = match a.get("before") {
            None | Some(Value::Null) => None,
            Some(v) => {
                Some(v.as_u64().filter(|b| *b > 0).ok_or("before is a height above 0: the blocks under it are listed")?)
            }
        };
        let client = self.client()?;
        let height = height_of(&client.status()?).ok_or("the node did not give its height")?;
        let acc = client.account(&who)?;
        let vesting = income::Snapshot::of(&acc.raw, height).vesting.iter().map(|v| v.1).fold(0, u64::saturating_add);
        let locked = vesting.saturating_add(income::vault_held(&acc.raw, Some(height), self.p.vault_drip_blocks));
        let mut q = format!("/api/history?addr={}", goose_rules::codec::to_hex(&who));
        if let Some(b) = before {
            q += &format!("&before={b}");
        }
        let heights = match client.call("GET", &q, None) {
            Ok(o) => Some(heights_under(o.get("heights"), before).ok_or("the node's history does not read")?),
            Err(e) if e.contains("not_found") => None, // a node from before 1.0.6 has no such call
            Err(e) => return Err(e),
        };
        let (mut sends, mut last, mut next) = (vec![], 0, None);
        for (n, &h) in heights.iter().flatten().enumerate() {
            if n == crate::explorer::ADDRESS_PAGE || sends.len() >= crate::explorer::ADDRESS_PAGE {
                next = Some(last);
                break;
            }
            // a block that left the chain meanwhile took its sends along
            if let Some((id, bytes, conf)) = self.read_block(&client, &format!("height={h}"), Some(h), None)? {
                sends.extend(crate::explorer::sends_of(&self.p, &id, &bytes, &who, conf)?);
            }
            last = h;
        }
        Ok(json!({"address": addr::encode(&who), "name": crate::explorer::name(&self.p, &who),
                  "balance_goose": send::show_amount(acc.balance, self.p.coin), "locked_goose": send::show_amount(locked, self.p.coin),
                  "sends_made": acc.nonce, "height": height, "history": heights.is_some(), "sends": sends, "next_before": next}))
    }

    /// `chain.stats`: the chain's totals and today's, as the node counts them (`explorer::stats`).
    fn chain_stats(&self) -> R {
        let client = self.client()?;
        let st = client.status()?;
        let height = height_of(&st).ok_or("the node did not give its height")?;
        let tip = match st.get("tip").and_then(Value::as_str) {
            Some(id) if height > self.p.genesis_height => self.read_block(&client, &format!("id={id}"), Some(height), Some(id))?,
            _ => None,
        };
        let day = client.call("GET", "/api/stats", None).ok(); // a node that is still counting, or does not count, has no day
        crate::explorer::stats(&self.p, height, &st, tip.as_ref().map(|b| &b.1[..]), day.as_ref())
    }

    // ------------------------------------------------------------------ the goose pool's own numbers (read only)
    /// Read the last result and, when due, start one background probe of the pool in use.
    fn pool_health(&self) -> R {
        let quiet = if self.mining_builtin_pool() {
            self.pool_quiet()
        } else {
            0
        };
        let mut i = lock(&self.inner);
        let primary = i.pool_url();
        if primary.is_empty() || i.keys.is_none() || i.settings.unread.is_some() || self.closed.load(Ordering::SeqCst) {
            return Ok(json!({"warning": null}));
        }
        if i.settings.own_node && !i.mining_on {
            i.pool_health.reset(); // its own node gives the balance: nothing here needs the pool
            return Ok(json!({"warning": null}));
        }
        let backup = pool_switch::backup_of(&self.cfg.net, primary);
        let main_quiet = if i.mining_on && backup.is_some() && !i.pool_health.backup_in_use {
            quiet
        } else {
            0
        };
        i.pool_health.observe_main_quiet(main_quiet);
        i.pool_health.collect();
        let at = i.pool_health.at();
        let own_node = i.settings.own_node;
        let warning = i.pool_health.warning(at, own_node, main_quiet);
        i.pool_health.next = i.pool_health.next.map(|next| next.min(at + POOL_HEALTH_EVERY));
        if i.pool_health.probe.is_none() && i.pool_health.next.is_none_or(|next| at >= next) {
            let url = i.pool_health.url(i.pool_url(), backup);
            let Ok(client) = self.pool_url_ok(url).and_then(|()| NodeClient::new(url, &self.p)) else {
                return Ok(json!({"warning": warning}));
            };
            let test_time = i.pool_health.test_time;
            let (send, result) = mpsc::channel();
            i.pool_health.probe = Some(PoolProbe { result, current: true });
            i.pool_health.next = Some(at + POOL_HEALTH_EVERY);
            drop(i);
            let _ = std::thread::Builder::new().name("pool health".into()).spawn(move || {
                let answered = client.call("GET", "/pool/info", None).map_or_else(
                    |e| e.starts_with("the node refused: ") && e != "the node refused: ?",
                    |_| true,
                );
                let _ = send.send((answered, test_time.unwrap_or_else(now)));
            });
        }
        Ok(json!({"warning": warning}))
    }

    /// One of the pool's read-only pages, asked of the goose pool whichever node the wallet uses. These pages
    /// are made for web pages too and carry fractions, which the node's own strict reader refuses, so the
    /// answer (at most 1 MiB) is read as plain JSON. None when the pool has no such page (404).
    fn pool_page(&self, path: &str) -> Result<Option<Value>, String> {
        let url = self.mining_pool_url();
        if url.is_empty() {
            return Err("this wallet has no goose pool".into());
        }
        self.pool_url_ok(&url)?;
        let (scheme, host, port) = goose_node::net::wire::peer_address(&url).ok_or("the pool's address does not read")?;
        let lim = goose_node::net::limits::NetLimits::default();
        let (status, body, _) = goose_node::net::client::fetch_bytes(&scheme, &host, port, path, 1 << 20, &lim)
            .map_err(|e| format!("the goose pool did not answer: {e}"))?;
        match (status, serde_json::from_slice::<Value>(&body)) {
            (200, Ok(v)) if v.is_object() => Ok(Some(v)),
            (404, _) => Ok(None),
            _ => Err("the goose pool's answer does not read".into()),
        }
    }

    /// `explorer.read`: one call of the explorer server at `url` ("": there is none), read as a pool's page is.
    pub fn explorer_read(&self, url: &str, a: &Value) -> R {
        if url.is_empty() {
            return Ok(json!({"off": true}));
        }
        crate::explorer::read_server(a, |path| {
            self.pool_url_ok(url)?;
            let (scheme, host, port) = goose_node::net::wire::peer_address(url).ok_or("the explorer server's address does not read")?;
            let lim = goose_node::net::limits::NetLimits::default();
            let (status, body, _) = goose_node::net::client::fetch_bytes(&scheme, &host, port, path, 1 << 20, &lim)
                .map_err(|e| format!("the explorer server did not answer: {e}"))?;
            Ok((status, serde_json::from_slice::<Value>(&body).ok().filter(Value::is_object)))
        })
    }

    /// `pool.stats`: the pool's `GET /pool/stats`, as numbers only (nothing else the pool says reaches a screen).
    fn pool_stats(&self) -> R {
        let o = self.pool_page("/pool/stats")?.ok_or("this goose pool does not serve its numbers")?;
        let mine = lock(&self.inner).keys.as_ref().map(|k| k.address());
        let list: Vec<Value> = o["miners"]
            .as_array()
            .map(|a| a.iter().filter_map(|m| pool_miner(m, mine.as_deref())).enumerate())
            .map(|a| a.filter(|(i, m)| *i < POOL_LIST_MAX || m["you"] == json!(true)).map(|(_, m)| m).collect())
            .unwrap_or_default();
        let p = &o["pool"];
        let mut out = json!({"time": count(&o["time"]), "hashrate": count(&p["hashrate"]), "miners": count(&p["miners"]),
            "sessions": count(&p["sessions"]), "miners_all_time": count(&p["miners_all_time"]),
            "window_shares": count(&p["window_shares"]), "blocks_found": count(&p["blocks_found"]),
            "shares": three(&p["shares"]), "blocks": three(&p["blocks"]), "list": list});
        if let (Some(out), Some(extra)) = (out.as_object_mut(), pool_extras(p, mine.as_deref()).as_object()) {
            out.extend(extra.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        Ok(out)
    }

    /// `pool.team`: the pool's `GET /pool/team` (where Kessler@Home team 79 stands), as numbers only. A pool
    /// that has no such call yet, or has not read the numbers, reads `ready` false.
    fn pool_team(&self) -> R {
        let Some(o) = self.pool_page("/pool/team")?.filter(|o| o["ready"] == json!(true)) else {
            return Ok(json!({"ready": false}));
        };
        // a day's sample; one with no day or no place is left out
        let day = |d: &Value| {
            let (day, rank) = (count(&d["day"]), count(&d["rank"]));
            (day > 0 && rank > 0).then(|| json!({"day": day, "rank": rank, "teams": count(&d["teams"]), "credit": count(&d["credit"])}))
        };
        let all: Vec<Value> = o["history"].as_array().map(|a| a.iter().filter_map(day).collect()).unwrap_or_default();
        let history = &all[all.len().saturating_sub(POOL_DAYS_MAX)..];
        // the leaderboard around the team (issue #124): places, numbers and a bounded public team name only
        let rung = |r: &Value| {
            let rank = count(&r["rank"]);
            (rank > 0).then(|| json!({"rank": rank, "name": pool_worker_name(&r["name"]), "credit": count(&r["credit"]),
                "recent_credit": count(&r["recent_credit"]), "us": r["us"] == json!(true)}))
        };
        let ladder: Vec<Value> = o["ladder"].as_array().map(|a| a.iter().take(POOL_LADDER_MAX).filter_map(rung).collect()).unwrap_or_default();
        Ok(json!({"ready": true, "team": crate::kessler::TEAM, "rank": count(&o["rank"]), "rank_recent": count(&o["rank_recent"]),
            "teams": count(&o["teams"]), "credit": count(&o["credit"]), "recent_credit": count(&o["recent_credit"]),
            "gap_ahead": o["gap_ahead"].as_u64().map(|_| count(&o["gap_ahead"])), "created": o["created"].as_u64().map(|_| count(&o["created"])),
            "updated": count(&o["updated"]),
            "first": day(&o["first"]), "history": history, "ladder": ladder}))
    }

    /// `pool.science`: the pool's `GET /pool/science` (the GPUs on team 79 and their speed), numbers and a bounded
    /// GPU model text only. A pool that has no such call yet, or has not read the numbers, reads `ready` false.
    fn pool_science(&self) -> R {
        let Some(o) = self.pool_page("/pool/science")? else {
            return Ok(json!({"ready": false, "missing": true}));   // an older pool without the call
        };
        if o["ready"] != json!(true) {
            return Ok(json!({"ready": false}));
        }
        Ok(pool_science_page(&o))
    }

    /// `report.send`: a bug report to this wallet's own goose pool (`POST /pool/report`, issues #107 and #198). The
    /// body holds the typed text, this wallet's version and the system, and in `more` what the person chose to add
    /// (what they were doing, a Discord name), the edition, the tab, the uptime, the mining and science state, and
    /// (unless `log` is false) the tail of the wallet's log, scrubbed of addresses, keys, paths and IPs
    /// ([`goose_node::net::desk::scrub`]). Never the address, keys, balance or other settings. `preview` true
    /// sends nothing and answers the report as text, exactly as the pool would get it.
    fn report_send(&self, a: &Value) -> R {
        use goose_node::net::desk;
        // a tab becomes a space and a soft hyphen goes, so a paste does not trip the desk's character rule
        let tidy = |k: &str| -> Result<String, String> {
            let t = match a.get(k) {
                None | Some(Value::Null) => String::new(),
                Some(v) => v.as_str().ok_or(format!("{k} is text"))?.to_string(),
            };
            Ok(t.replace('\t', " ").replace('\u{ad}', "").trim().to_string())
        };
        let text = tidy("text")?;
        let n = text.chars().count();
        if !(5..=1000).contains(&n) {
            return Err("Write between 5 and 1,000 characters.".into());
        }
        let doing = tidy("doing")?;
        if doing.chars().count() > desk::DOING_MAX {
            return Err("Say what you were doing in 500 characters or fewer.".into());
        }
        let contact = tidy("contact")?;
        if desk::field_ok(&contact, "contact").is_err() {
            return Err("A Discord name is up to 40 letters, digits, dots, dashes and underscores.".into());
        }
        let tab = desk::field_ok(&tidy("tab")?, "tab").unwrap_or_default();
        let with_log = a.get("log").and_then(Value::as_bool).unwrap_or(true);
        let preview = a.get("preview").and_then(Value::as_bool).unwrap_or(false);
        let os = if cfg!(windows) {
            "Windows"
        } else if cfg!(target_os = "macos") {
            "macOS"
        } else {
            "Linux"
        };
        let more = self.report_more(&doing, &contact, &tab, with_log);
        if preview {
            // `warn`: what was typed looks like a key, a password or secret words (a warning, never a block)
            let warn = desk::looks_secret(&text) || desk::looks_secret(&doing);
            return Ok(json!({"preview": report_preview(&text, os, &more), "warn": warn}));
        }
        let url = self.mining_pool_url();
        if url.is_empty() {
            return Err("Reports go through your goose pool.".into());
        }
        self.pool_url_ok(&url)?;
        // the desk takes a report only from a signed-in session (a sign-in names this pool and is signed by the wallet)
        let keys = self.keys().map_err(|_| "Unlock your wallet to send a report: the desk takes reports from signed-in wallets.".to_string())?;
        let (hello, _) = self.signin(&keys).map_err(|_| "The goose pool did not answer. Try again in a moment.".to_string())?;
        let (scheme, host, port) =
            goose_node::net::wire::peer_address(&url).ok_or("the pool's address does not read")?;
        let lim = goose_node::net::limits::NetLimits::default();
        let post = |body: &Value| {
            goose_node::net::client::fetch(
                &scheme,
                &host,
                port,
                "POST",
                "/pool/report",
                Some(body),
                1 << 16,
                false,
                &lim,
            )
            .map_err(|_| "The goose pool did not answer. Try again in a moment.".to_string())
        };
        // four hex digits the person can name the report by on Discord (not secret, not unique)
        let id = {
            use std::hash::{BuildHasher, Hasher};
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
            format!("{:04X}", h.finish() & 0xFFFF)
        };
        let mut more = more;
        more["id"] = json!(id);
        let session = NodeClient::new(&url, &self.p)?
            .call("POST", "/pool/hello", Some(&hello))
            .ok()
            .and_then(|r| r.get("session").and_then(Value::as_str).map(str::to_string))
            .ok_or("The goose pool did not sign you in. Try again in a moment.")?;
        let mut body = json!({"text": text, "app": VERSION, "os": os, "more": more, "session": session});
        let (mut status, mut o, _) = post(&body)?;
        if status == 400 {
            // a pool from before `more` and the sign-in rule refuses the keys: the plain report still goes
            let b = body.as_object_mut().unwrap();
            b.remove("more");
            b.remove("session");
            let again = post(&body)?;
            if again.0 != 401 {
                // a pool that knows the sign-in rule answers a plain report 401: keep its first, truer answer
                (status, o, _) = again;
            }
        }
        match (status, o.get("error").and_then(Value::as_str)) {
            (200, _) if o.get("ok") == Some(&json!(true)) => {
                Ok(json!({"id": if body.get("more").is_some() { json!(id) } else { Value::Null }}))
            }
            (429, _) => Err("The report desk is busy. Try again later.".into()),
            (401, _) => Err("The goose pool did not know your sign-in. Try again in a moment.".into()),
            (503, _) => Err("The report desk of your goose pool is closed. Try again later.".into()),
            (404, _) => Err("This goose pool does not take reports yet.".into()),
            (400, _) | (_, Some("bad_request")) => Err("The text has characters the desk does not take.".into()),
            _ => Err("The goose pool did not take the report. Try again later.".into()),
        }
    }

    /// The `more` of a report: only the keys that have something to say.
    fn report_more(&self, doing: &str, contact: &str, tab: &str, with_log: bool) -> Value {
        use goose_node::net::desk;
        let mut m = serde_json::Map::new();
        let mut put = |k: &str, v: String| {
            if !v.is_empty() {
                m.insert(k.into(), Value::String(v));
            }
        };
        put("doing", doing.to_string());
        put("contact", contact.to_string());
        put("edition", self.edition().name().to_string());
        put("tab", tab.to_string());
        let ms = self.mining_status().unwrap_or_default();
        let mining = if ms["on"] == json!(true) {
            format!(
                "{} {} {} threads",
                ms["state"].as_str().unwrap_or("on"),
                ms["mode"].as_str().unwrap_or(""),
                ms["threads"]
            )
        } else {
            "off".into()
        };
        put("mining", field40(&mining));
        let sc = self.science_status().unwrap_or_default();
        let gpu = sc["gpu"].as_str().unwrap_or("unknown");
        let science = match gpu {
            "on" if sc["boinc"] != json!("connected") => "on BOINC not reached".to_string(),
            "on" if sc["running"] == json!(true) => "on task running".to_string(),
            "on" => "on no task".to_string(),
            g => g.to_string(),
        };
        put(
            "science",
            field40(&format!("{science} {}", sc["client"].as_str().unwrap_or(""))),
        );
        // what the wallet already knows: no call to the node, so a report goes even when the node does not answer
        let height = lock(&self.inner).height.map(|h| format!(" {h}")).unwrap_or_default();
        let node = match self.full() {
            Some(f) => format!(" {} {} peers", if f.synced() { "synced" } else { "catching up" }, f.peers()),
            None if self.edition() == Edition::Full => " node down".into(),
            None => " light".into(),
        };
        let chain = format!("{}{height}{node}", self.cfg.net);
        put("chain", field40(&chain));
        if with_log {
            // the newest lines that fit, scrubbed before they leave the PC
            let lines = goose_node::net::guard::log::lines();
            let mut keep: Vec<String> = Vec::new();
            let mut used = 0;
            for l in lines.iter().rev() {
                let l = desk::scrub(&utc_clock(l));
                if used + l.len() + 1 > desk::LOG_MAX {
                    break;
                }
                used += l.len() + 1;
                keep.push(l);
            }
            keep.reverse();
            put("log", keep.join("\n"));
        }
        let mut v = Value::Object(m);
        v["uptime"] = json!(self.started.elapsed().as_secs());
        v
    }

    // ------------------------------------------------------------------ settings
    fn settings_get(&self) -> R {
        let (now_l, next_l) = self.schedule_at();
        let trouble = self.trouble();
        let i = lock(&self.inner);
        let s = &i.settings;
        Ok(
            json!({"threads": s.threads, "max_threads": max_threads(), "proxy": s.proxy, "pool_url": i.pool_url(),
                  "start_mining": s.start_mining, "open_alone": s.open_alone, "mining_waits": s.mining_waits, "mining_toasts": s.mining_toasts, "idle_lock": s.idle_lock,
                  "idle_lock_minutes": IDLE_LOCK_SECONDS / 60, "keep_in_tray": s.keep_in_tray, "faucet_seen": s.faucet_seen, "language": s.language, "own_node": s.own_node, "node_trouble": trouble, "classic_mining": s.classic_mining,
                  "unread": s.unread,
                  "schedule_on": s.schedule_on, "schedule": crate::schedule::to_json(&s.schedule),
                  "schedule_now": now_l.map(|(l, _)| l.name()), "schedule_next": next_l.map(|(m, l)| json!({"level": l.name(), "at": m}))}),
        )
    }

    /// The settings are the person's own, or the person has looked at the ones that stand in for them: mining and
    /// science may start.
    fn settings_known(&self) -> Result<(), String> {
        match lock(&self.inner).settings.unread {
            None => Ok(()),
            Some(_) => Err("your settings could not be read, so the wallet is offline: look at Settings first".into()),
        }
    }

    /// The person has looked at the settings that stand in for a file that could not be read: they are written, and
    /// the wallet goes online with them.
    fn settings_checked(&self) -> Result<(), String> {
        let proxy = {
            let mut i = lock(&self.inner);
            if i.settings.unread.is_none() {
                return Ok(());
            }
            i.settings.take_over(&self.cfg.data)?;
            i.settings.proxy.clone()
        };
        // the proxy first, then the way out
        crate::proxy::set(&proxy)?;
        crate::proxy::hold(false);
        Ok(())
    }

    /// The schedule's change in force now and the next one, (level, week minute), when the schedule is on, has
    /// changes and the PC's clock can be read.
    fn schedule_at(&self) -> (Option<(crate::schedule::Level, u32)>, Option<crate::schedule::At>) {
        let i = lock(&self.inner);
        let s = &i.settings;
        match crate::schedule::local_week_minute() {
            Some(w) if s.schedule_on => (
                crate::schedule::current(&s.schedule, w).map(|(m, l)| (l, m)),
                crate::schedule::next(&s.schedule, w),
            ),
            _ => (None, None),
        }
    }

    fn schedule_now(&self) -> Option<(crate::schedule::Level, u32)> {
        self.schedule_at().0
    }

    /// The weekly schedule (issue 81), at every tick of an open wallet. The change in force acts once, as the
    /// preset button does (the dials, then mining on), or as Rest (mining off once science is held; the science
    /// look holds science for as long as Rest is in force). After a start, a Rest in force stops mining again
    /// (`start_mining` may have started it); a preset does not act again. When Rest stopped mining and then ends
    /// by any route (the schedule switched off, the row changed), mining is given back. A locked wallet does not
    /// mine, so the change in force acts once it is opened. It never turns science on. After a crash it starts no
    /// mining either until the person's next own instruction (`Settings::mining_waits`): its changes move the dials.
    fn schedule_tick(&self) {
        use crate::schedule::Level;
        enum Act {
            Preset(Level, usize),
            Rest,
            Restore,
        }
        let Some(now_l) = crate::schedule::local_now() else { return };
        let max = max_threads();
        let mut retry_act = false;
        let act = {
            let mut i = lock(&self.inner);
            let cur = Some(&i.settings)
                .filter(|s| s.schedule_on)
                .and_then(|s| crate::schedule::current(&s.schedule, now_l.w));
            match cur {
                None if i.rest_stopped => {
                    if i.schedule_retry > now() {
                        return; // the give-back failed a moment ago: try again in a minute
                    }
                    i.rest_stopped = false;
                    i.schedule_retry = 0;
                    Act::Restore
                }
                None => return,
                Some((start, level)) => {
                    let at = crate::schedule::began(start, now_l);
                    let retry = i.schedule_retry != 0 && i.schedule_retry <= now();
                    if at == i.schedule_run && !retry {
                        return;
                    }
                    let retry = retry && at == i.schedule_run && !i.mining_on;
                    i.schedule_retry = 0;
                    i.schedule_run = at;
                    // later, not just other: when the clock goes back an hour for winter time, a change acted in
                    // the hour that repeats does not act again
                    let fresh = at > i.settings.schedule_done;
                    if fresh {
                        // kept first: a change that fails is not tried again at every tick
                        i.settings.schedule_done = at;
                        if let Some((_, gpu)) = level.preset(max) {
                            i.settings.gpu_pct = gpu;
                        }
                        let _ = i.settings.save(&self.cfg.data);
                    }
                    match level.preset(max) {
                        Some((threads, _)) if fresh || retry => {
                            retry_act = !fresh;
                            Act::Preset(level, threads)
                        }
                        None if !i.rest_stopped => Act::Rest,
                        _ => return,
                    }
                }
            }
        };
        // the dial and the Rest hold first: mining stops only once science is held
        let w = self.science_step_with(true, false);
        let (on, waits) = {
            let i = lock(&self.inner);
            (i.mining_on, i.settings.mining_waits && !i.mining_on)
        };
        let (r, name) = match act {
            Act::Preset(level, threads) if waits => {
                // after a crash mining waits for the person (#158): the change moves the dials and starts nothing
                let mut i = lock(&self.inner);
                i.rest_stopped = false;
                if !retry_act {
                    i.settings.threads = threads.clamp(1, max);
                    let _ = i.settings.save(&self.cfg.data);
                }
                (Ok(()), level.name())
            }
            Act::Preset(level, threads) => {
                lock(&self.inner).rest_stopped = false;
                // a retry keeps the threads as they are now: the person may have moved the dial since
                let r = self.apply_mining(true, if retry_act { None } else { Some(threads) });
                if r.is_err() {
                    lock(&self.inner).schedule_retry = now() + 60; // the pool may be back in a minute
                }
                (r, level.name())
            }
            Act::Rest if on && w != crate::science::Want::Run => {
                let r = self.apply_mining(false, None);
                lock(&self.inner).rest_stopped = r.is_ok();
                (r, "rest")
            }
            Act::Rest => (Ok(()), "rest"),
            Act::Restore if !on && !waits => {
                let r = self.apply_mining(true, None);
                if r.is_err() {
                    // the pool may be back in a minute: Rest's stop is still to give back
                    let mut i = lock(&self.inner);
                    i.rest_stopped = true;
                    i.schedule_retry = now() + 60;
                }
                (r, "off")
            }
            Act::Restore => return,
        };
        if let Err(e) = r {
            eprintln!("the schedule could not change mining: {e}");
        }
        self.event("schedule", json!({"level": name})); // the dials may have moved even when mining did not start
    }

    /// Every argument is checked before anything changes: a wrong one changes nothing. Then the switch to or
    /// from the wallet's own node (it can fail: nothing else has changed then), then the rest.
    fn settings_set(&self, a: &Value) -> R {
        let proxy = match a.get("proxy") {
            None => None,
            Some(p) => {
                let p = p
                    .as_str()
                    .ok_or("the proxy is text: socks5://host:port, http://host:port, or empty")?;
                crate::proxy::parse(p)?;
                Some(p.trim().to_string())
            }
        };
        let flag = |k: &str| {
            a.get(k)
                .map(|v| v.as_bool().ok_or(format!("{k} is true or false")))
                .transpose()
        };
        let start_mining = flag("start_mining")?;
        let open_alone = flag("open_alone")?;
        if open_alone == Some(true) && self.key_text().and_then(|t| keyfile::read_head(&t))?.protected {
            return Err("a wallet with a password never opens by itself".into());
        }
        let mining_toasts = flag("mining_toasts")?;
        let idle_lock = flag("idle_lock")?;
        let keep_in_tray = flag("keep_in_tray")?;
        let faucet_seen = flag("faucet_seen")?;
        let language = a
            .get("language")
            .map(|v| {
                v.as_str()
                    .filter(|l| crate::store::language_ok(l))
                    .map(String::from)
                    .ok_or("language is a code like en or zh-CN")
            })
            .transpose()?;
        let checked = flag("checked")?.unwrap_or(false);
        let own_node = flag("own_node")?;
        let classic_mining = flag("classic_mining")?;
        let schedule_on = flag("schedule_on")?;
        let schedule = a.get("schedule").map(crate::schedule::parse).transpose()?;
        let threads = a
            .get("threads")
            .map(|t| {
                t.as_u64()
                    .filter(|&t| t >= 1)
                    .ok_or("threads is a whole number, at least 1")
            })
            .transpose()?
            .map(|t| t as usize);
        let pool = match a.get("pool_url") {
            None => None,
            Some(u) => {
                let u = u
                    .as_str()
                    .ok_or("the goose pool's address is text, or empty to mine solo")?;
                let u = u.trim().trim_end_matches('/');
                if own_node.map(|o| !o).unwrap_or(self.edition() == Edition::Mini) {
                    return Err(
                        "light mode always uses a goose pool. Turn on Run my own node in Settings to change it.".into(),
                    );
                }
                self.pool_text_ok(u)?;
                Some(u.to_string())
            }
        };
        if let Some(o) = own_node {
            self.switch(o)?;
        }
        let mut proxy_new = false;
        if let Some(p) = proxy {
            {
                let mut i = lock(&self.inner);
                crate::proxy::set(&p)?;
                proxy_new = i.settings.proxy != p;
                if proxy_new {
                    i.pool_health.reset();
                }
                i.settings.proxy = p;
            }
            self.faucet.on_proxy_change();
        }
        if let Some(s) = start_mining {
            let mut i = lock(&self.inner);
            i.settings.start_mining = s;
            if s {
                i.settings.mining_waits = false; // switched on by the person after a crash: it counts again (#158)
            } else {
                i.settings.open_alone = false; // it opens by itself only to mine
            }
        }
        if let Some(o) = open_alone {
            let mut i = lock(&self.inner);
            i.settings.open_alone = o;
            if o {
                (i.settings.start_mining, i.settings.mining_waits) = (true, false);
            }
        }
        if let Some(s) = mining_toasts {
            lock(&self.inner).settings.mining_toasts = s;
        }
        if let Some(l) = idle_lock {
            lock(&self.inner).settings.idle_lock = l;
            if l {
                self.touch(); // the time counts from the switch, not from the last use before it
            }
        }
        if let Some(k) = keep_in_tray {
            lock(&self.inner).settings.keep_in_tray = k;
        }
        if let Some(s) = faucet_seen {
            lock(&self.inner).settings.faucet_seen = s;
        }
        if let Some(l) = language {
            lock(&self.inner).settings.language = l;
        }
        if let Some(c) = classic_mining {
            lock(&self.inner).settings.classic_mining = c;
            goose_node::mine::rx::set_classic(c); // the mining threads switch over at once
        }
        if let Some(t) = threads {
            let on = lock(&self.inner).mining_on;
            if on && self.keys().is_ok() {
                self.apply_mining(true, Some(t))?;
            } else {
                lock(&self.inner).settings.threads = t.clamp(1, max_threads());
            }
        }
        lock(&self.inner).settings.save(&self.cfg.data)?;
        if proxy_new {
            self.science_step(true); // the science client must not go on with the old one (`Watch::rpc`)
        }
        if let Some(u) = pool {
            self.set_pool(&u)?;
        }
        // the schedule last, once everything else took: a refused or failed call has not changed it
        if schedule_on.is_some() || schedule.is_some() {
            let before = self.schedule_now();
            {
                let mut i = lock(&self.inner);
                let s = &mut i.settings;
                s.schedule_on = schedule_on.unwrap_or(s.schedule_on);
                if let Some(l) = schedule {
                    s.schedule = l;
                }
                if schedule_on == Some(true) {
                    s.mining_waits = false; // switched on by the person after a crash: it starts mining again (#158)
                }
                let w = crate::schedule::local_week_minute();
                let after = w.filter(|_| s.schedule_on).and_then(|w| crate::schedule::current(&s.schedule, w));
                // a change in force that is new acts now (below), as if its time had just come; an edit that leaves
                // the same change in force (a row added for another day) leaves what the person set by hand
                if after.map(|(m, l)| (l, m)) != before {
                    s.schedule_done = 0;
                }
                s.save(&self.cfg.data)?;
                i.schedule_run = 0;
                i.schedule_retry = 0;
            }
            if self.keys().is_ok() {
                self.schedule_tick();
            }
            self.science_step_with(true, false); // a Rest that ended, or began, is seen at once
        }
        // last of all: what was set in this same call is what the wallet goes online with
        if checked {
            self.settings_checked()?;
        }
        self.settings_get()
    }

    /// A pool address as the wallet takes it (empty is fine: solo): the same check wherever it is used.
    fn pool_text_ok(&self, url: &str) -> Result<(), String> {
        pool_text_ok(&self.cfg, url)
    }

    /// Which goose pool the wallet mines for. Empty means mining solo, and only the wallet's own node can do
    /// that. The same check as everywhere else: https, or this computer. Mining moves over at once.
    fn set_pool(&self, url: &str) -> Result<(), String> {
        let _one = lock(&self.engine_gate); // a switch to light waits: a choice undone below must not change its pool
        let url = url.trim().trim_end_matches('/');
        if self.edition() == Edition::Mini {
            return Err(
                "light mode always uses a goose pool. Turn on Run my own node in Settings to change it.".into(),
            );
        }
        self.pool_text_ok(url)?;
        let old = {
            let mut i = lock(&self.inner);
            if i.pool_url() != url {
                i.pool_health.reset();
            }
            let saved = std::mem::replace(&mut i.settings.pool_url, url.to_string());
            let old = (saved, i.settings.solo, i.run_pool.take(), i.pool_name.take());
            i.settings.solo = url.is_empty();
            old
        };
        let go = || -> Result<(), String> {
            if lock(&self.inner).mining_on && self.keys().is_ok() {
                self.apply_mining(true, None)?;
            }
            lock(&self.inner).settings.save(&self.cfg.data)
        };
        if let Err(e) = go() {
            // nothing changes: the old pool comes back and mining goes back to it
            {
                let mut i = lock(&self.inner);
                if i.pool_url() != old.2.as_deref().unwrap_or(&old.0) {
                    i.pool_health.reset();
                }
                i.settings.pool_url = old.0;
                i.settings.solo = old.1;
                i.run_pool = old.2;
                i.pool_name = old.3;
            }
            if lock(&self.inner).mining_on && self.keys().is_ok() {
                let _ = self.apply_mining(true, None);
            }
            return Err(e);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ science
    /// GPU science as the person set it, and what BOINC on this PC is doing (crate::science: the
    /// wallet never starts science that the person stopped or paused, and stops it when it quits).
    /// Linking a Kessler@Home account: [`Backend::link_words`].
    fn science_step(&self, force: bool) -> crate::science::Want {
        self.science_step_with(force, false)
    }

    /// `resume`: the person just turned science on or resumed it here; only then is BOINC's GPU given back.
    fn science_step_with(&self, force: bool, resume: bool) -> crate::science::Want {
        if self.science_availability.disabled_reason().is_some() {
            return crate::science::Want::Off;
        }
        // a turn-on or resume the person just made counts for whichever look comes first
        let resume = resume | self.science_resume.swap(false, Ordering::SeqCst);
        let undoing = lock(&self.science).resume_pending();
        {
            // A pause that has run out, or a stop the wallet made and the person has not undone (quit, a
            // restart), is a stop: the switch reads "off" until the person turns science on. Nothing
            // here ever turns it back on by itself.
            let mut i = lock(&self.inner);
            let s = &mut i.settings;
            let ran_out = s.paused_until != 0 && s.paused_until <= now();
            let left_stopped = s.science_held && s.paused_until == 0 && !resume && !undoing;
            if s.gpu_on && (ran_out || left_stopped) {
                s.gpu_on = false;
                s.paused_until = 0;
                let _ = s.save(&self.cfg.data);
            }
        }
        let (on, until, bat, limit, mut held, gpu_pct) = {
            let i = lock(&self.inner);
            let s = &i.settings;
            (s.gpu_on, s.paused_until, s.pause_on_battery, s.temp_limit_c, s.science_held, s.gpu_pct)
        };
        let was = held;
        let battery = crate::power::on_battery();
        let rest = self.schedule_now().is_some_and(|(l, _)| l == crate::schedule::Level::Rest);
        let mut watch = lock(&self.science);
        watch.rest = rest;
        if self.closed.load(Ordering::SeqCst) {
            return crate::science::Want::Off;
        }
        let w = watch.step(&mut held, force, resume, on, until, now(), bat, battery, limit);
        // The dial only slows science that is running. Off, paused, held or closing: everything is thawed.
        // Set while the science lock is still held, so two looks at once cannot leave an older answer in force.
        let pct = if w == crate::science::Want::Run && !self.closed.load(Ordering::SeqCst) { gpu_pct } else { 100 };
        let own = if pct < 100 { watch.own_pid() } else { None }; // only the wallet's own client is ever slowed
        lock(&self.throttle).set(pct, own);
        drop(watch);
        if held != was {
            let mut i = lock(&self.inner);
            i.settings.science_held = held;
            let _ = i.settings.save(&self.cfg.data);
        }
        w
    }

    fn science_status(&self) -> R {
        use crate::science::Want;
        let w = self.science_step(false);
        let (paused_until, pause_on_battery, temp_limit_c, gpu_pct, held, proxied) = {
            let i = lock(&self.inner);
            let s = &i.settings;
            (s.paused_until, s.pause_on_battery, s.temp_limit_c, s.gpu_pct, s.science_held, !s.proxy.is_empty())
        };
        let t = now();
        let sc = lock(&self.science);
        // A stop the wallet could not make: the BOINC installed on this PC runs but does not answer the wallet. An
        // off or a pause whose lasting stop BOINC already took (`science_held`) stays made while BOINC is silent;
        // battery and heat holds are timed, so they need BOINC to answer.
        let stop_unsure = w != Want::Run
            && !(held && matches!(w, Want::Off | Want::Paused))
            && sc.client == "installed"
            && !sc.boinc.is_empty()
            && !matches!(sc.boinc.as_str(), "connected" | "BOINC is not running" | "the wallet is closing");
        let gpu = match w {
            Want::Off => "off",
            Want::Run => "on",
            _ => "paused",
        };
        let note = match w {
            // the wallet's own client was just started and has not answered yet (#85: it may take minutes)
            Want::Run if sc.boinc == "starting" => {
                "Science is starting. This can take a few minutes; the wallet waits for it.".to_string()
            }
            Want::Run if sc.boinc != "connected" => format!(
                "GPU science runs through BOINC, and the wallet cannot reach it: {}.",
                sc.boinc.trim_end_matches('.')
            ),
            // no task runs on the GPU but some are here: say why (BOINC holds them, or one starts in a moment)
            // and what the CPU guard has to say comes first
            Want::Run => {
                let own_way = "Science runs in the BOINC you installed, and that does not use the proxy in Settings.";
                let own_way = (proxied && sc.client == "installed").then(|| own_way.to_string());
                sc.cpu_note().or_else(|| sc.waiting_note()).or(own_way).unwrap_or_default()
            }
            // off or paused, but the BOINC on this PC did not take the wallet's stop: the screen must not say science
            // is stopped as if it were. A battery or heat hold keeps its own words in front.
            w if stop_unsure => format!(
                "{}The wallet could not stop BOINC's GPU work: {}. BOINC may still be using the GPU: stop it in BOINC \
                 Manager.",
                match w {
                    Want::Battery | Want::Rest => format!("{} ", w.words()),
                    // the card's temperature is measured only while it can be read now
                    Want::Hot if sc.temp_c.is_some() => format!("{} ", w.words()),
                    Want::Hot => "Paused: the GPU was at or above your temperature limit. ".to_string(),
                    _ => String::new(),
                },
                sc.boinc.trim_end_matches('.')
            ),
            Want::Hot if sc.temp_c.is_none() => "Paused: the GPU was at or above your temperature limit, and its \
                temperature cannot be read now. Science goes on once a reading shows the card has cooled; turning \
                science off and on again ends the pause."
                .to_string(),
            w => w.words().to_string(),
        };
        drop(sc);
        // the account first, then the sign-out's end (#106), then the link: one answer never says "signed out" with a
        // link that the sign-out already stopped
        let acct = self.account_view();
        self.settle_sign_out();
        let (link, user, code, link_note) = self.link_words();
        let note = if let Some(reason) = self.science_availability.disabled_reason() {
            reason.into()
        } else if note.is_empty() {
            link_note.clone()
        } else {
            note
        };
        // looked up before the science lock is held again: nothing that touches the disk waits inside it
        let installed_account = {
            let (offer, dirs) = {
                let sc = lock(&self.science);
                (sc.client == "bundled" && !self.signed_in_locked(&sc), sc.installed_dirs.clone())
            };
            offer && crate::science::installed_account_file(dirs.as_deref()).is_some()
        };
        let sc = lock(&self.science);
        Ok(
            json!({"gpu": gpu, "paused_until": if paused_until > t { json!(paused_until) } else { Value::Null },
                  "pause_on_battery": pause_on_battery, "temp_limit_c": temp_limit_c, "gpu_pct": gpu_pct, "gpu_pct_live": sc.client == "bundled" && lock(&self.throttle).working(),
                  "on_battery": crate::power::on_battery(), "temp_c": sc.temp_c, "boinc": sc.boinc, "stop_unsure": stop_unsure,
                  "tasks_hour": sc.finished_within(3600, now()), "tasks_day": sc.finished_within(86_400, now()),
                  "running": sc.running, "progress": sc.progress.map(|p| (p * 1000.0).round() / 1000.0), "linked": link == "linked" || link == "move waiting", "user": user,
                  "link": link, "code": code, "link_note": link_note, "allow_move_to": self.allowed_move(),
                  "team": 79, "note": note, "client": sc.client, "account": acct.0, "account_name": acct.1,
                  "team_state": acct.2, "setup_note": acct.3,
                  // a BOINC the person installed has a Kessler account this wallet could use (asked about first)
                  "installed_account": installed_account}),
        )
    }

    /// (account, account_name, team_state, setup_note) of `science.status`.
    fn account_view(&self) -> (&'static str, Value, &'static str, String) {
        let a = self.account.snapshot();
        let sc = lock(&self.science);
        if sc.client != "bundled" {
            return ("none", Value::Null, "unknown", String::new());
        }
        // signed in = the client's own account file is there (BOINC writes it on attach and removes it on detach);
        // the name and the team are what the client last said
        let signed = sc
            .bundle
            .as_ref()
            .is_some_and(|b| b.data.join(format!("account_{}.xml", crate::kessler::HOST)).exists());
        let name = sc
            .kessler
            .as_ref()
            .map(|p| p.user_name.clone())
            .filter(|n| !n.is_empty() && signed);
        // the team the client itself reports, for a run that has tried no join (a restart with the account signed in)
        let client_team = sc.kessler.as_ref().map(|p| p.team_name.clone());
        drop(sc);
        // a job that failed after the account was handed over (BOINC slow to answer) is not a failed account
        let account = match a.phase {
            "working" => "working",
            _ if signed => "signed in",
            "failed" => "failed",
            _ => "none",
        };
        let team = match (account, a.team_joined, client_team) {
            ("signed in", Some(false), _) => "not joined",
            ("signed in", Some(true), _) => "joined",
            ("signed in", None, Some(t)) => team_from_client(&t),
            _ => "unknown",
        };
        let mut note = a.note.clone();
        if note.is_empty() && account == "signed in" && team == "not joined" {
            note = a.team_note.clone();
        }
        (account, name.map(Value::from).unwrap_or(Value::Null), team, note)
    }

    /// `science.sign_in {email, password}`: starts the job; the password goes straight into the job.
    fn science_sign_in(&self, a: &Value) -> R {
        let email = a.get("email").and_then(Value::as_str).map(str::trim).unwrap_or("");
        let pw = zeroize::Zeroizing::new(a.get("password").and_then(Value::as_str).unwrap_or("").to_string());
        if email.is_empty() || pw.is_empty() {
            return Err("email and password are both needed".into());
        }
        // linking by itself only for a wallet that is not linked and has not asked for a user (never a switch)
        let unlinked = lock(&self.inner).settings.sci_user == 0 && {
            let l = lock(&self.link);
            l.viewed && l.seen.as_ref().is_none_or(|s| s["user_id"].is_null())
        };
        let link = self.keys().ok().filter(|_| unlinked).map(|k| goose_wallet::link::code(&k));
        self.start_account_job(crate::account::Job::SignIn {
            email: email.to_string(),
            password: pw,
            link,
        })
    }

    /// `science.create_account {name, email, password, invite}`: the person filled in the form for a new Kessler@Home
    /// account. All four are checked here first; the password goes straight into the job, as for a sign-in.
    fn science_create_account(&self, a: &Value) -> R {
        let field = |k: &str| a.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("");
        let (name, email, invite) = (field("name"), field("email"), field("invite"));
        let pw = zeroize::Zeroizing::new(a.get("password").and_then(Value::as_str).unwrap_or("").to_string());
        crate::kessler::new_account_ok(name, email, &pw, invite)?;
        if self.signed_in() {
            return Err("this wallet is signed in to Kessler@Home already: sign out first to use another account".into());
        }
        // a wallet is paid by one Kessler user at most (08 §2): a second account could never pay this one
        let (wanted, viewed, paid) = {
            let wanted = lock(&self.inner).settings.sci_user != 0;
            let l = lock(&self.link);
            (wanted, l.viewed, l.seen.as_ref().is_some_and(|s| !s["user_id"].is_null()))
        };
        if wanted || paid {
            return Err("this wallet has a Kessler@Home account linked or waiting to be linked: sign in to that one".into());
        }
        let link = self.keys().ok().filter(|_| viewed).map(|k| goose_wallet::link::code(&k));
        self.start_account_job(crate::account::Job::Create {
            name: name.to_string(),
            email: email.to_string(),
            password: pw,
            invite: invite.to_string(),
            link,
        })
    }

    /// `science.sign_in_key {key}`: the person pasted their Kessler@Home account key (e.g. `570_` and 32 hex digits).
    /// The format is checked here; the key goes straight into the job and is never put in an answer, an error or a log.
    fn science_sign_in_key(&self, a: &Value) -> R {
        let key = zeroize::Zeroizing::new(a.get("key").and_then(Value::as_str).map(str::trim).unwrap_or("").to_string());
        if key.is_empty() {
            return Err("paste the account key from your Kessler@Home account".into());
        }
        if !crate::kessler::is_key(&key) {
            return Err("that does not look like a Kessler@Home account key: it is made of digits and the letters a to f, e.g. 570_ and 32 more".into());
        }
        let unlinked = lock(&self.inner).settings.sci_user == 0 && {
            let l = lock(&self.link);
            l.viewed && l.seen.as_ref().is_none_or(|s| s["user_id"].is_null())
        };
        let link = self.keys().ok().filter(|_| unlinked).map(|k| goose_wallet::link::code(&k));
        self.start_account_job(crate::account::Job::SignInKey { key, link })
    }

    /// `science.sign_out`: science off, then the bundled client lets go of the account. A link that is still
    /// waiting for the code stops too (#106): the wallet no longer asks for an account it is not signed in to, so a
    /// sign-in with the wrong account is undone by signing out. A link the chain already shows is not touched.
    fn science_sign_out(&self) -> R {
        // the job first (it holds the client up until it is over), then the switch. The switch goes off even when
        // the job cannot start (one is running, the wallet is closing): the person asked for science off.
        let job = self.start_account_job(crate::account::Job::SignOut);
        let off = self.science_set(&json!({"gpu": "off"}));
        job?;
        lock(&self.link).unlink_after_out = true;
        off
    }

    /// After a sign-out that is over (#106): if it worked (the client has no account now), a link still waiting for
    /// the code stops, so the wallet no longer asks for an account it is not signed in to. A sign-out that failed
    /// leaves the link alone (the wallet is still signed in), and so does a link the chain shows. Run from the tick and
    /// from `science.status`, so the screens see it as soon as the job ends.
    fn settle_sign_out(&self) {
        if !lock(&self.link).unlink_after_out || self.account.snapshot().phase == "working" {
            return;
        }
        let out = !self.signed_in();
        let waiting = {
            let mut l = lock(&self.link);
            if !std::mem::take(&mut l.unlink_after_out) {
                return;
            }
            l.seen.as_ref().is_none_or(|s| s["user_id"].is_null())
        };
        if out && waiting && lock(&self.inner).settings.sci_user != 0 {
            let _ = self.set_sci_user(0);
        }
    }

    /// `science.use_installed_account`: the person said yes to "use the Kessler account from your BOINC?". The
    /// wallet reads the key from that BOINC's account file for this one job (it keeps no copy), gives it to the
    /// wallet's own client, joins team 79 and links as a sign-in does. A missing or unreadable file changes
    /// nothing: the person signs in as before.
    fn science_use_installed_account(&self) -> R {
        if self.signed_in() {
            return Err("this wallet is signed in to Kessler@Home already: sign out first to use another account".into());
        }
        let dirs = lock(&self.science).installed_dirs.clone();
        let file = crate::science::installed_account_file(dirs.as_deref())
            .ok_or("no Kessler@Home account in the BOINC on this PC could be read: sign in here instead")?;
        let unlinked = lock(&self.inner).settings.sci_user == 0 && {
            let l = lock(&self.link);
            l.viewed && l.seen.as_ref().is_none_or(|s| s["user_id"].is_null())
        };
        let link = self.keys().ok().filter(|_| unlinked).map(|k| goose_wallet::link::code(&k));
        self.start_account_job(crate::account::Job::UseInstalled { file, link })
    }

    fn science_join_team(&self) -> R {
        self.start_account_job(crate::account::Job::JoinTeam)
    }

    fn start_account_job(&self, job: crate::account::Job) -> R {
        self.settings_known()?;
        self.settle_sign_out(); // the last sign-out's end is settled before the next job can sign in again
        if self.closed.load(Ordering::SeqCst) {
            return Err("the wallet is closing".into());
        }
        if lock(&self.science).bundle.is_none() {
            return Err(
                "this wallet has no BOINC of its own on this PC: sign in to Kessler@Home in the BOINC you have".into(),
            );
        }
        self.account.begin(self.science.clone(), job)?;
        self.science_status()
    }

    fn science_set(&self, a: &Value) -> R {
        if let Some(reason) = self.science_availability.disabled_reason() {
            return if a["gpu"] == "off" && a["pause_hours"].as_u64() != Some(0) {
                self.science_status()
            } else {
                Err(reason.into())
            };
        }
        if a.get("gpu").and_then(Value::as_str) == Some("on") {
            self.settings_known()?;
        }
        let mut resume = false;
        let ended_wait;
        // the dial is checked first, so a refused value changes nothing else
        let gpu_pct = match a.get("gpu_pct") {
            None => None,
            Some(p) => Some(p.as_u64().filter(|p| (30..=100).contains(p)).ok_or("gpu_pct is 30 to 100")?),
        };
        {
            let mut i = lock(&self.inner);
            let s = &mut i.settings;
            if let Some(g) = a.get("gpu") {
                s.gpu_on = match g.as_str() {
                    Some("on") => true,
                    Some("off") => false,
                    _ => return Err("gpu is \"on\" or \"off\"".into()),
                };
                if s.gpu_on {
                    // the person turned it on here: BOINC's GPU is given back now
                    s.paused_until = 0;
                    resume = true;
                    self.science_resume.store(true, Ordering::SeqCst);
                }
            }
            if let Some(h) = a.get("pause_hours") {
                let h = h.as_u64().filter(|&h| h <= 24).ok_or("pause_hours is 0 to 24")?;
                s.paused_until = if h == 0 { 0 } else { now() + h * 3600 };
                if h == 0 {
                    resume = true; // "Resume now"
                    self.science_resume.store(true, Ordering::SeqCst);
                }
            }
            if let Some(b) = a.get("pause_on_battery") {
                s.pause_on_battery = b.as_bool().ok_or("pause_on_battery is true or false")?;
            }
            if let Some(t) = a.get("temp_limit_c") {
                s.temp_limit_c = t
                    .as_u64()
                    .filter(|t| (60..=95).contains(t))
                    .ok_or("temp_limit_c is 60 to 95")?;
            }
            if let Some(p) = gpu_pct {
                s.gpu_pct = p;
            }
            // the person's own turn-on after a crash: nothing waits for them any more (#158)
            ended_wait = resume && s.gpu_on && std::mem::take(&mut s.mining_waits);
            s.save(&self.cfg.data)?;
        }
        if ended_wait && matches!(self.schedule_now(), Some((crate::schedule::Level::Rest, _))) {
            // as when a wallet opens during the schedule's Rest (`opened`): mining that the setting would have
            // started rests, and is given back when Rest ends
            let mut i = lock(&self.inner);
            if i.settings.start_mining && i.keys.is_some() && !i.mining_on {
                i.rest_stopped = true;
            }
        }
        // science that works needs the CPU to mine too: switch mining on at the person's thread count (at least 1)
        let mut started = None;
        if resume && self.science_needs_cpu() && !lock(&self.inner).mining_on {
            started = Some(self.apply_mining(true, None));
        }
        self.science_step_with(true, resume);
        let mut st = self.science_status()?;
        match started {
            Some(Ok(())) => {
                st["mining_started"] = json!(true);
                st["mining_note"] = json!("Mining is on too. Your science is paid only in blocks this wallet helps mine, \
                                           and one CPU thread is enough.");
            }
            Some(Err(e)) => {
                st["mining_note"] = json!(format!("Mining could not start ({e}). Your science is paid only in blocks \
                                                   this wallet helps mine, so start mining on the Mine tab."));
            }
            None => {}
        }
        Ok(st)
    }

    /// (link, user, code, note): `link` is "none", "waiting for the code", "linked" or "move waiting".
    fn link_words(&self) -> (&'static str, Value, Value, String) {
        let (want, fetchers, allowed) = {
            let i = lock(&self.inner);
            (i.settings.sci_user, i.settings.fetchers.len(), i.settings.allow_move_to.clone())
        };
        let code = self.keys().ok().map(|k| goose_wallet::link::code(&k));
        // what linking by itself last said ("" when it worked or did not run)
        let auto_note = self.account.snapshot().link_note;
        let l = lock(&self.link);
        let seen = l.seen.as_ref();
        let seen_user = seen
            .and_then(|s| s["user_id"].as_str())
            .and_then(|u| u.parse::<u32>().ok());
        let move_to = seen.and_then(|s| s["move_to"].as_str()).map(str::to_ascii_lowercase);
        let moving = seen.is_some_and(|s| !s["move_to"].is_null());
        let code_v = code.clone().map(Value::from).unwrap_or(Value::Null);
        if let Some(u) = seen_user {
            if moving && !allowed.is_empty() && move_to.as_deref() == Some(allowed.as_str()) {
                return ("linked", json!(u.to_string()), code_v,
                    format!("Kessler@Home user {u} is moving to your other wallet, as you allowed. \
                             This wallet does not cancel it."));
            }
            if moving && code.is_none() {
                return ("move waiting", json!(u.to_string()), code_v, MOVE_WHILE_LOCKED.into());
            }
            if moving {
                return ("move waiting", json!(u.to_string()), code_v,
                    "Someone who knows your Kessler@Home password asked to move your science pay to another wallet. \
                     This wallet cancels it. Change your Kessler password.".into());
            }
            if want != 0 && want != u {
                // asked for before a wallet refused it: nothing is sent for it
                return ("linked", json!(u.to_string()), code_v,
                    format!("Kessler@Home user {u} pays this wallet. A wallet is paid by one Kessler user at most, so \
                             user {want} cannot be linked here: link it to another wallet."));
            }
            return ("linked", json!(u.to_string()), code_v,
                format!("Kessler@Home user {u} pays this wallet. Leave the code in your Kessler name: it tells your other \
                         wallets that this account is taken."));
        }
        if want == 0 {
            let how = match &code {
                Some(c) => format!("put {c} in your Kessler user name, in place of any old [goose:...] code, then enter your \
                                        Kessler user ID here"),
                None => "open your wallet to see the code for your Kessler user name".into(),
            };
            let mut n = format!("Link your Kessler@Home account: {how}.");
            if !auto_note.is_empty() {
                n = format!("The wallet could not link by itself: {}. {n}", auto_note.trim_end_matches('.'));
            }
            return ("none", Value::Null, code_v, n);
        }
        let c = code.as_deref().unwrap_or("the code");
        let mut n = if auto_note.is_empty() && self.account.signed_in_as() == Some(want) {
            format!("The wallet put {c} in your Kessler@Home user name and is linking it by itself.")
        } else if !auto_note.is_empty() {
            format!(
                "The wallet could not put its code in your Kessler@Home name by itself: {}. Put {c} in your Kessler@Home \
                 user name, in place of any old [goose:...] code.",
                auto_note.trim_end_matches('.')
            )
        } else {
            format!("Put {c} in your Kessler@Home user name, in place of any old [goose:...] code.")
        };
        n.push_str(
            " The link can take up to about four and a half hours to show, and a new Kessler account has to finish \
             its first task first.",
        );
        n.push_str(
            " If this Kessler account pays another wallet now, that wallet cancels this move whenever it is open \
             (running and unlocked) in the next 7 days, unless you first give it this wallet's address (Science, \
             Allow a move). If it cancels this move, a new try can start 7 days after this one.",
        );
        if fetchers == 0 {
            n.push_str(" The fetchers that confirm links are not running on this network yet, so the link waits.");
        } else if !l.heard.is_empty() {
            n.push_str(&format!(" Last answer: {}.", l.heard.trim_end_matches('.')));
        }
        ("waiting for the code", json!(want.to_string()), code_v, n)
    }

    /// `science.link {user_id}`: the Kessler@Home user ID to link (null stops asking). The request is
    /// signed and sent from the tick, every 5 minutes, until the chain shows the link.
    fn science_link(&self, a: &Value) -> R {
        self.keys()?;
        self.settle_sign_out(); // a sign-out that is over stops its waiting link first, never the ID typed now
        let u = match a.get("user_id") {
            None | Some(Value::Null) => 0,
            Some(v) => v
                .as_u64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                .and_then(|u| u32::try_from(u).ok())
                .filter(|&u| u >= 1)
                .ok_or("a Kessler user ID is a whole number, 1 or more (it is on your Kessler account page)")?,
        };
        // an address is paid by one Kessler user at most (08 §2): a request for another user while one pays this
        // wallet could never be confirmed, and would be sent for ever. Not while the paying user is moving to the
        // person's other wallet, as allowed: this wallet is free for another user once that is done.
        let (paying, leaving) = {
            let allowed = lock(&self.inner).settings.allow_move_to.clone();
            let l = lock(&self.link);
            let (p, moving) = link_view(l.seen.as_ref(), &allowed);
            (p, link_leaves(l.seen.as_ref(), p, moving))
        };
        if let Some(p) = paying.filter(|&p| u != 0 && u != p && !leaving) {
            return Err(format!(
                "Kessler@Home user {p} pays this wallet, and a wallet is paid by one Kessler user at most: link user \
                 {u} to another wallet"
            ));
        }
        self.set_sci_user(u)?;
        // the person's own choice: a user ID that linking by itself found earlier never replaces it
        let _ = self.account.take_found();
        self.science_status()
    }

    fn set_sci_user(&self, u: u32) -> Result<(), String> {
        {
            let mut i = lock(&self.inner);
            i.settings.sci_user = u;
            i.settings.save(&self.cfg.data)?;
        }
        let mut l = lock(&self.link);
        l.request = None;
        l.sent_at = 0;
        l.heard.clear();
        Ok(())
    }

    /// Whether the bundled client has a Kessler@Home account (its own account file is there).
    fn signed_in(&self) -> bool {
        let sc = lock(&self.science);
        self.signed_in_locked(&sc)
    }

    fn signed_in_locked(&self, sc: &crate::science::Watch) -> bool {
        sc.client == "bundled"
            && sc.bundle.as_ref().is_some_and(|b| b.data.join(format!("account_{}.xml", crate::kessler::HOST)).exists())
    }

    /// Linking by itself (crate::account), from the tick: a user ID found becomes the link request, only for
    /// a wallet that is not linked and asks for no user (never a switch); a signed-in wallet with no link tries
    /// it once a run, and again every 30 minutes while it does not work. A wallet that asks for a user the chain
    /// does not show yet also tries, so that its code takes the place of an older one in the name (a typed user
    /// ID with a Goose3 test code left in the name); once its code is in that account's name it stops asking.
    /// Nothing here starts the science client.
    fn auto_link_step(&self, paid_by: Option<u32>) {
        let want = lock(&self.inner).settings.sci_user;
        if let Some(id) = self.account.take_found() {
            // only for the account the client is signed in to now: never one it was signed out of (#106)
            if want == 0 && paid_by.is_none() && self.signed_in() {
                let _ = self.set_sci_user(id);
            }
            return;
        }
        let Ok(keys) = self.keys() else { return };
        if paid_by.is_some() || self.account.busy() || !self.signed_in() {
            return;
        }
        if want != 0 && self.account.signed_in_as() == Some(want) {
            return; // this wallet's code is in the typed account's name: the link request does the rest
        }
        {
            let mut l = lock(&self.link);
            let t = now();
            if t < l.auto_at + AUTO_LINK_SECONDS {
                return;
            }
            l.auto_at = t;
        }
        self.account.begin_link(self.science.clone(), goose_wallet::link::code(&keys), want);
    }

    /// The other wallet the person allowed a move to, as goose1..., or null.
    fn allowed_move(&self) -> Value {
        let h = lock(&self.inner).settings.allow_move_to.clone();
        goose_rules::codec::from_hex(&h)
            .ok()
            .and_then(|b| <[u8; 32]>::try_from(b).ok())
            .map(|a| Value::from(addr::encode(&a)))
            .unwrap_or(Value::Null)
    }

    /// `science.allow_move {to}`: the person's other wallet (goose1...) that this wallet's Kessler
    /// account may move to without this wallet cancelling it; null clears it.
    fn science_allow_move(&self, a: &Value) -> R {
        self.keys()?;
        let hex = match a.get("to") {
            None | Some(Value::Null) => String::new(),
            Some(_) => {
                let to = self.check_address(a)?;
                let x = addr::decode(to["address"].as_str().unwrap()).unwrap();
                goose_rules::codec::to_hex(&x)
            }
        };
        {
            let mut i = lock(&self.inner);
            i.settings.allow_move_to = hex;
            i.settings.save(&self.cfg.data)?;
        }
        self.science_status()
    }

    /// 08 §10.4, from the tick: the request goes to every fetcher every 5 minutes until the chain
    /// shows the link (signed again when it is half its life old); while the chain shows a move of
    /// this wallet's account that it did not ask for, a new keep record goes out every 5 minutes.
    fn link_step(&self, keys: &Keys, height: Option<u64>, acc: &goose_wallet::node::Account) {
        self.settle_sign_out();
        use goose_wallet::link;
        let seen = acc.raw.get("science").cloned();
        let (want, fetchers, allowed) = {
            let i = lock(&self.inner);
            (i.settings.sci_user, i.settings.fetchers.clone(), i.settings.allow_move_to.clone())
        };
        let Some(h) = height else { return };
        let t = now();
        let (paid_by, moving) = link_view(seen.as_ref(), &allowed);
        lock(&self.link).viewed = true;
        self.auto_link_step(paid_by);
        let want = if want == 0 { lock(&self.inner).settings.sci_user } else { want };
        // A wanted user that is never to be sent: another user pays this wallet and stays (an older wallet asked for
        // it), or the paying user is the wanted one and moves to the person's other wallet, as allowed. Forgotten, so
        // nothing is sent for it later.
        let leaving = link_leaves(seen.as_ref(), paid_by, moving);
        let want = if want != 0 && paid_by.is_some_and(|p| (p != want) != leaving) {
            let mut i = lock(&self.inner);
            i.settings.sci_user = 0;
            let _ = i.settings.save(&self.cfg.data);
            drop(i);
            let mut l = lock(&self.link);
            l.request = None;
            l.sent_at = 0;
            l.heard.clear();
            0
        } else {
            want
        };
        let mut out: Vec<(&'static str, Vec<u8>)> = vec![];
        let mut warn = None;
        {
            let mut l = lock(&self.link);
            l.seen = seen;
            // locked again: a waiting move is looked for at once, and said again (it is then no longer cancelled)
            (l.warned_locked, l.locked_next) = (false, 0);
            // a move of the account this wallet is paid by, that it did not ask for: a new keep
            // record every 5 minutes, signed at the tip (08 §10.4)
            match (paid_by, moving) {
                (Some(u), true) => {
                    if !l.warned {
                        l.warned = true;
                        warn = Some(u);
                    }
                    if !fetchers.is_empty() && t >= l.kept_at + link::SEND_SECONDS {
                        l.kept_at = t;
                        if let Ok(r) = link::keep(&self.p, keys, u, h) {
                            out.push(("keep", r));
                        }
                    }
                }
                _ => l.warned = false,
            }
            // the request, every 5 minutes until the chain shows the asked-for user paying this wallet
            // (not while another user pays this wallet: an address is paid by one user at most)
            if want != 0 && paid_by.is_none() && !fetchers.is_empty() && t >= l.sent_at + link::SEND_SECONDS {
                l.sent_at = t;
                let fresh = matches!(&l.request, Some((u, made, _)) if *u == want && made + link::RESIGN_BLOCKS > h && *made <= h);
                if !fresh {
                    l.request = link::request(&self.p, keys, want, h).ok().map(|r| (want, h, r));
                }
                if let Some((_, _, r)) = &l.request {
                    out.push(("request", r.clone()));
                }
            }
        }
        if let Some(u) = warn {
            self.event("science_move", json!({"user": u.to_string()}));
        }
        for (target, record) in out {
            self.to_fetchers(fetchers.clone(), target, record);
        }
    }

    /// The tick of a locked wallet. It has no keys, so it cannot sign the keep record that cancels a move of its
    /// science pay (08 §10.4), but its address is in the head of the key file: it asks its node (or the goose pool, in
    /// light mode) for the account as an open wallet does, only as often as a keep record would go out, and says once
    /// that a move is waiting and that it has to be opened. A failed look is tried again after a minute.
    fn locked_look(&self) {
        let t = now();
        {
            let mut l = lock(&self.link);
            if t < l.locked_next && l.locked_next <= t + goose_wallet::link::SEND_SECONDS {
                return;
            }
            l.locked_next = t + 60;
        }
        let head = self.key_text().ok().and_then(|x| keyfile::read_head(&x).ok()); // of this run, not a file put in its place
        let Some(me) = head.and_then(|h| addr::decode(&h.addr)) else { return };
        let Ok(c) = self.client() else { return };
        // a node that is still catching up shows moves that ended long ago
        let Ok(st) = c.status() else { return };
        if tip_time(&st).is_none_or(|x| x + 86_400 < t) {
            return;
        }
        let Ok(acc) = c.account(&me) else { return };
        let seen = acc.raw.get("science").cloned();
        let allowed = lock(&self.inner).settings.allow_move_to.clone();
        let (paid_by, moving) = link_view(seen.as_ref(), &allowed);
        if self.keys().is_ok() {
            return; // opened meanwhile: its own look comes next, and it can cancel
        }
        let warn = {
            let mut l = lock(&self.link);
            l.locked_next = t + goose_wallet::link::SEND_SECONDS;
            l.seen = seen;
            let user = paid_by.filter(|_| moving);
            let warn = user.filter(|_| !l.warned_locked);
            l.warned_locked = user.is_some();
            warn
        };
        if let Some(u) = warn {
            self.event("science_move", json!({"user": u.to_string(), "locked": true}));
        }
    }

    /// The Kessler user whose science pay someone asked to move away from this wallet, as last seen on the chain.
    fn move_seen(&self) -> Option<u32> {
        let allowed = lock(&self.inner).settings.allow_move_to.clone();
        let (user, moving) = link_view(lock(&self.link).seen.as_ref(), &allowed);
        user.filter(|_| moving)
    }

    /// Hands one record to every fetcher at once, on a thread of its own: a slow fetcher never holds
    /// the tick. What they say to a request is kept for the link card.
    fn to_fetchers(&self, fetchers: Vec<String>, kind: &'static str, record: Vec<u8>) {
        // fetchers/PROTOCOL.md §6: POST /submit {"type", "hex"} -> {"result", "reason"}
        let body = json!({"type": kind, "hex": goose_rules::codec::to_hex(&record)});
        let (p, link) = (self.p.clone(), self.link.clone());
        let _ = std::thread::Builder::new().name("fetchers".into()).spawn(move || {
            let heard: Vec<String> = std::thread::scope(|sc| {
                let hs: Vec<_> = fetchers
                    .iter()
                    .take(8)
                    .map(|f| {
                        let (p, body) = (&p, &body);
                        sc.spawn(move || {
                            match NodeClient::new(f, p).and_then(|c| c.call("POST", "/submit", Some(body))) {
                                Ok(o) => {
                                    let r = o.get("result").and_then(Value::as_str).unwrap_or("?");
                                    match o.get("reason").and_then(Value::as_str).filter(|x| !x.is_empty()) {
                                        Some(why) => format!("{r} ({why})"),
                                        None => r.to_string(),
                                    }
                                }
                                Err(e) => e,
                            }
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
            });
            if kind == "request" {
                // a fetcher's words are shown on a screen: plain printable text, short
                let mut w: Vec<String> = heard
                    .into_iter()
                    .map(|x| x.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(120).collect())
                    .collect();
                w.dedup();
                lock(&link).heard = w.join("; ");
            }
        });
    }

    // ------------------------------------------------------------------ the science look
    /// One look at GPU science, as the person set it (a panic is caught: the next look comes all the same).
    pub fn science_tick(&self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.science_step(false);
        }));
    }

    /// Starts the science look on a thread and timer of its own, apart from the tick: it needs no key, no node
    /// and no network, so a tick held up by a slow link (Tor, a slow pool, a long look for sends) can never let a
    /// battery or heat hold run out, or keep a pause that ran out from being seen. The look itself comes every
    /// `science::EVERY`; the thread wakes every second so that a look is never late by more than that. It ends
    /// when the wallet closes.
    pub fn start_science(self: &Arc<Self>) {
        if self.science_availability.disabled_reason().is_some() {
            return;
        }
        let b = Arc::downgrade(self);
        let started = std::thread::Builder::new().name("science".into()).spawn(move || loop {
            let Some(b) = b.upgrade() else { return };
            if b.closed.load(Ordering::SeqCst) {
                return;
            }
            b.science_tick();
            drop(b);
            std::thread::sleep(std::time::Duration::from_secs(1));
        });
        if started.is_err() {
            eprintln!("the science thread could not be started: the tick looks at science instead");
            self.science_in_tick.store(true, Ordering::SeqCst);
        }
    }

    /// The person used the wallet just now: the idle lock counts from here.
    fn touch(&self) {
        self.last_touch.store(now(), Ordering::SeqCst);
    }

    /// The idle lock is on, the wallet has a password to lock with, and nobody used it for IDLE_LOCK_SECONDS.
    /// A wallet with no password has nothing to lock: it stays as it is and mining carries on.
    /// Never while a send is being made: the send reads the keys again after it asks the node for its quote.
    fn idle_lock_due(&self) -> bool {
        let Ok(_no_send) = self.sending.try_lock() else { return false };
        let on = lock(&self.inner).settings.idle_lock;
        on && now().saturating_sub(self.last_touch.load(Ordering::SeqCst)) >= IDLE_LOCK_SECONDS && self.key_protected()
    }

    /// The open wallet's key file has a password (also when it cannot be told).
    fn key_protected(&self) -> bool {
        self.key_text().ok().and_then(|t| keyfile::read_head(&t).ok()).is_none_or(|h| h.protected)
    }

    /// Makes the last use `secs` ago. For tests.
    pub fn set_idle_for(&self, secs: u64) {
        self.last_touch.store(now().saturating_sub(secs), Ordering::SeqCst);
    }

    /// What the chain's science entry for this wallet says, taken as the tick takes it: with an open wallet the
    /// link step runs on it (at height 1). For tests.
    pub fn set_science_seen(&self, science: Value) {
        match self.keys() {
            Ok(k) => {
                let mut raw = serde_json::Map::new();
                if !science.is_null() {
                    raw.insert("science".into(), science);
                }
                self.link_step(&k, Some(1), &goose_wallet::node::Account { balance: 0, nonce: 0, raw });
            }
            Err(_) => lock(&self.link).seen = (!science.is_null()).then_some(science),
        }
    }

    /// Looks at science more often than `science::EVERY`. For tests.
    pub fn set_science_every(&self, t: std::time::Duration) {
        lock(&self.science).every = Some(t);
    }

    // ------------------------------------------------------------------ the tick
    /// Every few seconds: the balance, new blocks, sends that landed, the sign-in renewed. Events
    /// for the screens come from here.
    pub fn tick(&self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.tick_once()));
    }

    /// This run has lasted `t`: once that is long enough, a crash or a power cut from here on is not taken for mining that
    /// crashes the wallet, and the next start opens by itself again (`Settings::on_trial`). One save in each such run.
    pub fn ran_for(&self, t: Duration) {
        let mut i = lock(&self.inner);
        if i.settings.on_trial && t >= WELL_AFTER {
            i.settings.on_trial = false;
            let _ = i.settings.save(&self.cfg.data);
        }
    }

    fn tick_once(&self) {
        // GPU science is looked after on a thread of its own (`start_science`): a slow tick never holds it
        if self.science_in_tick.load(Ordering::SeqCst) {
            self.science_tick();
        }
        // updates work while the wallet is locked: they never touch the keys
        self.update.tick(self.started.elapsed());
        self.ran_for(self.started.elapsed());
        {
            let mut i = lock(&self.inner);
            if i.activity.unsaved {
                let _ = i.activity.save(&self.cfg.data);
            }
        }
        if self.update.take_changed() {
            self.event("update", self.update.status());
        }
        self.node_watch();
        self.stop_again();
        self.key_file_look();
        let Ok(keys) = self.keys() else { return self.locked_look() };
        // the idle lock: as the Lock button does (mining stops; science is not touched), then the screens hear
        if self.idle_lock_due() {
            let _ = self.lock();
            self.event("locked", json!({"why": "idle"}));
            return;
        }
        self.schedule_tick();
        // the pool sign-in is signed again an hour before it ends
        if self.signin_due() {
            let _ = self.refresh_mining(Tell::SignIn);
        }
        let ours = self.mining_builtin_pool();
        let quiet = if ours { self.pool_quiet() } else { 0 };
        self.pool_switch_tick(ours, quiet, pool_answers);
        // the whole tick asks one node, also when the person switches between light mode and the own node meanwhile:
        // the new one may be far behind, and says of a send that it is nowhere
        let full = self.full();
        let c = match &full {
            Some(f) => NodeClient::new(&f.url, &self.p),
            None => self.client(),
        };
        let Ok(c) = c else { return };
        let Ok(st) = c.status() else { return };
        let Ok(acc) = c.account(&keys.addr) else { return };
        let height = height_of(&st);
        // the drips are worked out from the account at a known block: when a block came between the two
        // answers, the next tick asks again
        let dripping = ["vesting", "held"].iter().any(|k| acc.raw.get(*k).and_then(Value::as_array).is_some_and(|a| !a.is_empty()));
        let drips = height.map(|h| income::Snapshot::of(&acc.raw, h));
        let (stirred, paid) = {
            let i = lock(&self.inner);
            let paid = match (&i.drips, &drips) {
                (Some(a), Some(b)) if i.last.is_some() => a.paid_until(b, self.p.vault_drip_blocks),
                _ => (0, 0, false),
            };
            (i.last.is_none_or(|l| l != (acc.balance, acc.nonce)), paid)
        };
        // a change in the account or its drips must belong to the same tip as the blocks read below
        if (dripping || stirred || paid != (0, 0, false)) && c.status().ok().and_then(|s| s.get("tip").cloned()) != st.get("tip").cloned() {
            return;
        }
        // where the sends on their way are, by the node's own lookup by id (crate::tracker): once for each
        // new block, and again after a look that left something undecided
        if let Some(h) = height {
            lock(&self.looks).note(h, st.get("tip").and_then(Value::as_str), acc.nonce);
            // a send's block that this chain cannot have (a test network that started again) holds nothing back
            let mut i = lock(&self.inner);
            let (g, bt) = (self.p.genesis_time, self.p.block_time);
            if tracker::let_go_unreached(&mut i.activity.items, h, tip_time(&st), g, bt) {
                let _ = i.activity.save(&self.cfg.data);
            }
        }
        let (asks, inb, consumed, offer_tips, mut rechecks_changed) = {
            let mut i = lock(&self.inner);
            let sched = lock(&self.looks);
            let tip = height.unwrap_or(0);
            let inb = sched.in_block(&i.activity.items, tip);
            let mut asks = tracker::watched(&i.activity.items, &sched, tip);
            // the highest block this wallet has seen for itself: a node below it is still syncing. So is one that has
            // not come as far as the last look
            let floor = tracker::own_send_floor(&i.activity.items);
            let there = height.filter(|_| !self.behind_last_look(&i.activity, &keys.addr, &st));
            let (rechecks, changed) = sched.recheck(&mut i.activity.items, there, floor);
            // the sends whose number the account has used: the only ones an older pool is looked through for
            let consumed: std::collections::HashSet<String> = i
                .activity
                .items
                .iter()
                .filter(|x| x.kind == "sent" && x.nonce.is_some_and(|n| n < acc.nonce))
                .filter_map(|x| x.id.clone())
                .collect();
            let offer_tips = i.activity.items.iter().filter(|item| item.kind == "sent")
                .filter_map(|item| Some((item.id.clone()?, item.offer_tip?))).collect();
            asks.extend(rechecks);
            sched.skipped_first(&mut asks);
            (asks, inb, consumed, offer_tips, changed)
        };
        let eyes = tracker::Eyes {
            client: &c,
            local: full.as_ref().map(|f| &f.node),
            p: &self.p,
        };
        let me = addr::encode(&keys.addr);
        let mut moves = tracker::Moves::default();
        let mut unrecorded_nonce_delta = 0;
        let mut seen_changed = false;
        let mut undecided = false;
        let mut looked_whole = false;
        if !asks.is_empty() {
            match height {
                None => undecided = true,
                Some(h) => {
                    let key = tracker::Key {
                        height: h,
                        tip: st.get("tip").and_then(Value::as_str).map(str::to_string),
                        nonce: acc.nonce,
                    };
                    if lock(&self.looks).due(&key) {
                        let looked = {
                            let sched = lock(&self.looks);
                            eyes.look(&asks, h, &|id| consumed.contains(id) && sched.scan_ok(id), &offer_tips)
                        };
                        let mut i = lock(&self.inner);
                        moves = tracker::apply(&mut i.activity.items, &looked, acc.nonce);
                        rechecks_changed |= tracker::rechecked(&mut i.activity.items, &looked);
                        unrecorded_nonce_delta = moves.numbers;
                        if let Some(seen) = i.activity.seen.as_mut().filter(|s| s.addr == me) {
                            if moves.out != 0 || unrecorded_nonce_delta != 0 {
                                seen.pending_balance.out += std::mem::take(&mut moves.out);
                                seen.pending_balance.nonce_delta += std::mem::take(&mut unrecorded_nonce_delta);
                                seen_changed = true;
                            }
                        }
                        if let Some(offer) = &mut i.foreground_offer {
                            if moves.landed.iter().any(|(id, _)| id == &offer.id)
                                || moves.undone.contains(&offer.id)
                            {
                                offer.superseded = true;
                            }
                        }
                        let mut sched = lock(&self.looks);
                        sched.after_look(&looked);
                        if looked.complete {
                            let base = i.activity.seen.as_ref().filter(|s| s.addr == me).map(|s| s.nonce);
                            undecided = moves.conflict || sched.owes_look(&i.activity.items, base, acc.nonce);
                            looked_whole = !undecided;
                            sched.scanned(&looked);
                            sched.looked_in_block(&i.activity.items, h, &inb);
                            sched.done(key, !moves.deferred && !undecided);
                        } else {
                            undecided = true;
                            sched.done(key, false);
                        }
                    } else {
                        looked_whole = true;
                    }
                }
            }
        }
        // the sends and mining rewards since the last look (outside the lock: the node is asked)
        let tip = height.and(st.get("tip").and_then(Value::as_str)).filter(|id| crate::store::valid_tip(id));
        let today = crate::store::today(now());
        let day = match tip_time(&st).map(|t| now().saturating_sub(t)) {
            Some(0..=3_600) => today,
            Some(3_601..=86_400) => today.saturating_sub(1),
            _ => 0,
        };
        let moved = moves.changed;
        let should_look = |i: &Inner, behind: bool, has_seen| {
            !undecided && !behind && if i.last.is_none() { has_seen }
                else { stirred || paid != (0, 0, false) || moved || i.activity.seen.as_ref().is_some_and(|s|
                    s.addr == me && s.pending_balance != PendingBalance::default()) }
        };
        let closed_gain = |i: &Inner, previous: Option<&Seen>, looking| {
            previous.filter(|s| looking && i.last.is_none() && (i.closed_check || i.catching_up)
                && i128::from(s.nonce) + s.pending_balance.nonce_delta == i128::from(acc.nonce)
                && height.is_some_and(|h| h >= s.height))
                .map(|s| i128::from(acc.balance) - i128::from(s.balance) + s.pending_balance.out)
                .filter(|&gain| gain > 0)
        };
        let (read_from, last, link_from, since, check_fork) = {
            let i = lock(&self.inner);
            let behind = self.behind_last_look(&i.activity, &keys.addr, &st);
            let previous = i.activity.seen.as_ref().filter(|s| s.addr == me);
            let last_height = i.last.and(i.drips.as_ref()).map(|d| d.height).or(previous.map(|s| s.height));
            let link_from = if i.last.is_some() { i.last_tip.as_deref() } else { previous.map(|s| s.tip.as_str()) }
                .filter(|id| !id.is_empty());
            let looking = should_look(&i, behind, previous.is_some());
            let closed_gain = closed_gain(&i, previous, looking);
            let check_fork = looking && !matches!((height, last_height), (Some(h), Some(was)) if h < was)
                && (last_height.is_some_and(|h| i.activity.mined_near(h, tracker::DEEP) > 0)
                    || previous.is_some_and(|s| s.trail.iter().any(|m| m.mining > 0)));
            let since = i.last.filter(|_| looking).and(i.drips.as_ref()).map(|d| d.height)
                .or(last_height.filter(|_| closed_gain.is_some() && link_from.is_some()));
            (previous.cloned(), i.last, link_from.map(str::to_owned), since, check_fork)
        };
        let look = match (since, height) {
            (Some(a), Some(b)) => income::receipts(&eyes, &keys.addr, a, link_from.as_deref(), b, tip),
            _ => None,
        }
        .unwrap_or_default();
        let trail = read_from.as_ref().map_or(&[][..], |s| s.trail.as_slice());
        let fork = if check_fork {
            income::fork(|h| eyes.block_at(h), &self.p, trail, link_from.as_deref(), &look, height.unwrap_or(0), tip)
        } else {
            income::Fork::At(trail.len())
        };
        let landed = std::mem::take(&mut moves.landed);
        let changed;
        {
            let mut i = lock(&self.inner);
            if height.is_some() && height != i.height {
                i.height = height;
                drop(i);
                self.event("block", json!({"height": height, "time": tip_time(&st)}));
                i = lock(&self.inner);
            }
            let nonce_was = i.last.map(|l| l.1);
            let behind = self.behind_last_look(&i.activity, &keys.addr, &st);
            if !undecided && !behind {
                // a send that was taken as paid when the account's number passed it, and whose number is free
                // again (its block was replaced): the balance it paid for came back, and that is not a receipt
                for x in i.activity.items.iter_mut().filter(|x| x.kind == "sent" && x.absorbed) {
                    if x.status.is_pending() && x.nonce.is_some_and(|n| n >= acc.nonce) {
                        moves.out -= x.amount as i128 + x.fee as i128;
                        x.absorbed = false;
                    }
                    // one refused over its number was taken as paid too, but nothing of it is taken back
                    // here (what came back is the cost of the send that held the number, and that send
                    // takes it back itself): only the mark goes, so that it counts if it lands after all
                    if x.status.refused_over_number() && x.nonce.is_some_and(|n| n >= acc.nonce) {
                        x.absorbed = false;
                    }
                }
            }
            // a node that is behind the last look (a wallet's own node that starts empty, a pool that lags): what
            // its balance gains until it gets there was listed already, so nothing is measured from it
            let last_was = i.last;
            let balance_was = last_was.map(|l| l.0);
            if behind {
                i.last = None;
                i.last_tip = None;
                i.catching_up = true;
            }
            let previous = i.activity.seen.as_ref().filter(|s| s.addr == me);
            let (look, fork) = if last_was != last
                || previous.map(|s| (s.height, &s.tip, &s.trail))
                    != read_from.as_ref().map(|s| (s.height, &s.tip, &s.trail))
            {
                (income::Look { sends: look.sends, ..income::Look::default() }, income::Fork::Unknown)
            } else {
                (look, fork)
            };
            let looking = should_look(&i, behind, previous.is_some());
            let closed_gain = closed_gain(&i, previous, looking);
            let last_height = i.last.and(i.drips.as_ref()).map(|d| d.height).or(previous.map(|s| s.height));
            let last_nonce = i.last.map(|l| l.1).or(previous.map(|s| s.nonce));
            let reset = matches!((height, last_height), (Some(h), Some(was)) if h < was);
            let carried = previous.map_or_else(PendingBalance::default, |s| s.pending_balance);
            let payment_delta = PendingBalance {
                out: carried.out.saturating_add(moves.out),
                nonce_delta: carried.nonce_delta.saturating_add(unrecorded_nonce_delta),
            };
            let sure = matches!((height, last_height), (Some(h), Some(was)) if h >= was)
                && last_nonce.is_some_and(|n| i128::from(acc.nonce) - i128::from(n) == payment_delta.nonce_delta);
            let near = |a: &Activity, blocks| last_height.map_or(0, |h| a.mined_near(h, blocks));
            let mut seen = previous.cloned().unwrap_or_default();
            if !undecided && !behind {
                if reset {
                    (seen.owed, seen.owed_at, seen.owed_mined, seen.doubt) = (0, 0, 0, 0);
                    seen.trail.clear();
                } else if seen.owed > 0 && height.is_some_and(|h| h > seen.owed_at.saturating_add(OWED_BLOCKS)) {
                    seen.doubt = seen.doubt.saturating_add(seen.owed.min(seen.owed_mined));
                    (seen.owed, seen.owed_mined) = (0, 0);
                }
            }
            let mut mining = 0;
            let mut lines = [("pool", 0), ("vault", 0), ("payout", 0), ("mined", 0), ("received", 0)];
            if let Some((bal, _)) = i.last {
                // what came in: the change in balance that the sends which landed do not explain. While a
                // look is undecided nothing is written and the balance it is measured from stays.
                let came = (acc.balance as i128) - (bal as i128) + payment_delta.out;
                // the account's number moved and no whole look said why (another copy of this wallet sent):
                // the change in balance is not explained, so no line is written for it
                let unexplained = nonce_was.is_some_and(|n| n != acc.nonce) && !looked_whole
                    && (carried == PendingBalance::default() || !sure);
                // a line for each send to this wallet, with its sender, id and block. The blocks say them,
                // whatever the balance sums to
                let (mut named, mut again) = (0i128, 0u64);
                for r in &look.sends {
                    // listed already: its block was replaced and it is in a later one
                    if i.activity.items.iter().any(|x| x.kind == "received" && x.id.as_ref() == Some(&r.id)) {
                        again = again.saturating_add(r.amount);
                        continue;
                    }
                    named += i128::from(r.amount);
                    i.activity.push(Item {
                        kind: "received".into(),
                        amount: r.amount,
                        fee: 0,
                        other: Some(addr::encode(&r.from)),
                        id: Some(r.id.clone()),
                        nonce: None,
                        height: Some(r.height),
                        time: now(),
                        status: Status::InBlock(r.height),
                        raw: None,
                        absorbed: false,
                        send_intents: vec![],
                        faucet_invoice: None,
                        faucet_invoice_expires_at: None,
                        faucet_sender: None,
                        refusal_check: None,
                        offer_tip: None,
                    });
                }
                let (pool, vault, went) = paid;
                let lost_tranche = !look.linked && went;
                let (mut pool, mut vault) = if lost_tranche { (0, 0) } else { (pool, vault) };
                let x = came - named;
                let rest = x - i128::from(pool) - i128::from(vault);
                let fall = if !unexplained && !lost_tranche && !look.linked && sure { income::base_units(-rest) } else { 0 };
                if looking && !reset {
                    income::account_for_fork(&mut seen, fork, fall, height.unwrap_or(0), |n| near(&i.activity, n));
                }
                if !undecided && !unexplained {
                    let (payout, mined, received) = if rest >= 0 {
                        mining = look.counted(rest);
                        look.after_drips(rest, again, &mut seen)
                    } else if lost_tranche || fall > 0 {
                        (0, 0, 0)
                    } else {
                        (pool, vault) = (0, 0);
                        (0, 0, income::base_units(x))
                    };
                    lines = [
                        ("pool", pool), ("vault", vault), ("payout", payout), ("mined", mined), ("received", received),
                    ];
                }
                changed = bal != acc.balance;
            } else {
                changed = !behind || balance_was.is_some_and(|b| b != acc.balance);
                if looking && !reset {
                    let came = i128::from(acc.balance) - i128::from(seen.balance) + payment_delta.out;
                    let fall = if sure { income::base_units(-came) } else { 0 };
                    income::account_for_fork(&mut seen, fork, fall, height.unwrap_or(0), |n| near(&i.activity, n));
                }
                // After a start or catch-up, what came in is one plain line if the blocks do not join.
                // Our own sends must explain every change of account number.
                if let Some(gain) = closed_gain {
                    let (payout, mined, rest) = if look.linked {
                        mining = look.counted(gain);
                        look.after_drips(gain, 0, &mut seen)
                    } else {
                        (0, 0, income::base_units(gain))
                    };
                    let kind = if i.closed_check { "closed" } else { "received" };
                    lines[2..].copy_from_slice(&[("payout", payout), ("mined", mined), (kind, rest)]);
                }
            }
            if !undecided {
                for (kind, amount) in lines {
                    if amount != 0 {
                        i.activity.push(Item {
                            kind: kind.into(),
                            amount,
                            fee: 0,
                            other: None,
                            id: None,
                            nonce: None,
                            height,
                            time: now(),
                            status: Status::InBlock(height.unwrap_or(0)),
                            raw: None,
                            absorbed: false,
                            send_intents: vec![],
                            faucet_invoice: None,
                            faucet_invoice_expires_at: None,
                            faucet_sender: None,
                            refusal_check: None,
                            offer_tip: None,
                        });
                        if day > 0 {
                            i.activity.count(&me, kind, amount, today);
                        }
                    }
                }
                if !reset && (looking || !behind && last_height.is_none()) {
                    seen.mark(height.unwrap_or(0), tip, mining);
                }
                // a look from a node that is behind does not replace a later one
                if !behind {
                    seen_changed |= i.activity.looked(&me, reset, day, now());
                }
                let seen = Seen {
                    addr: me.clone(),
                    balance: acc.balance,
                    nonce: acc.nonce,
                    pending_balance: PendingBalance::default(),
                    height: height.unwrap_or(0),
                    tip: tip.unwrap_or("").into(),
                    ..seen
                };
                if !behind && i.activity.seen.as_ref() != Some(&seen) {
                    i.activity.seen = Some(seen);
                    seen_changed = true;
                }
                // a send whose number the account has used and that no look found: what it cost is in this
                // balance now, so finding it later adds nothing
                // (and so is one refused over its number, which a later look may find in a block)
                for x in i.activity.items.iter_mut().filter(|x| {
                    x.kind == "sent" && (x.status.is_pending() || x.status.refused_over_number())
                }) {
                    if x.nonce.is_some_and(|n| n < acc.nonce) {
                        x.absorbed = true;
                    }
                }
                if !behind {
                    i.closed_check = false;
                    i.catching_up = false;
                    i.last = Some((acc.balance, acc.nonce));
                    i.last_tip = tip.map(str::to_owned);
                    i.drips = drips;
                }
            }
            if (undecided || behind) && payment_delta != carried {
                if let Some(seen) = i.activity.seen.as_mut().filter(|s| s.addr == me) {
                    seen.pending_balance = payment_delta;
                    seen_changed = true;
                }
            }
            if moved || changed || seen_changed || rechecks_changed || !look.sends.is_empty() {
                let _ = i.activity.save(&self.cfg.data);
            }
        }
        for (id, height) in landed {
            self.event("landed", json!({"id": id, "height": height}));
        }
        self.resend(&c, full.as_ref().map(|f| &f.node), &keys.addr, acc.nonce, &st);
        self.link_step(&keys, height, &acc);
        if changed {
            if let Ok(b) = self.balance() {
                self.event("balance", b);
            }
        }
        if lock(&self.inner).mining_on {
            if let Ok(m) = self.mining_status() {
                self.event("mining", m);
            }
        }
    }

    /// The node (`st`: its /api/status) has not come as far as the block of the last look at `addr` (`Activity::seen`,
    /// kept over a restart): it may not have the money or the sends that look saw. See [`income::behind`] for a last
    /// look that this chain cannot reach.
    fn behind_last_look(
        &self,
        a: &Activity,
        addr: &goose_rules::hash::Addr,
        st: &serde_json::Map<String, Value>,
    ) -> bool {
        a.seen.as_ref().is_some_and(|s| {
            s.addr == addr::encode(addr)
                && income::behind(s.height, height_of(st), tip_time(st), now(), self.p.block_time)
        })
    }

    /// Sends still on their way are offered again every minute: a node that restarted or dropped
    /// one takes it back, and one the chain now refuses is marked refused, so its nonce is free for
    /// the next send. A send is refused only by the node's own word, and only by a node that is not behind
    /// this wallet's own sends nor behind its last look (a node that is syncing does not have the money yet, while
    /// the send waits elsewhere and lands): for a number the account has used, the node says the number is used, the
    /// account (read again) shows it used, no lower-numbered send of this wallet is still open, and the
    /// node's lookup finds the send in no block and not waiting. Not finding an ordinary send never refuses it
    /// (expired faucet rocket payments whose nonce is unused are softly released as `invoice_expired`, still tracked 120 blocks).
    fn resend(
        &self,
        c: &NodeClient,
        local: Option<&Arc<goose_node::net::node::Node>>,
        addr: &goose_rules::hash::Addr,
        nonce: u64,
        st: &serde_json::Map<String, Value>,
    ) {
        let tip = height_of(st);
        // (id, signed bytes, number, optional rocket invoice deadline) of the sends on their way; the numbers
        // of the sends still open (on their way, or in a block not yet deep); whether the node has not reached
        // the highest block any send of this wallet is in, or the last look, or its height is not believable:
        // then it is not asked for a refusal
        type Due = Vec<(String, String, Option<u64>, Option<u64>)>;
        let now_s = now();
        let (due, mut pending_counts, mut open_counts, behind): (
            Due,
            std::collections::HashMap<u64, usize>,
            std::collections::HashMap<u64, usize>,
            bool,
        ) = {
            // A foreground send saves its bytes before offering them.
            let Ok(_no_send) = self.sending.try_lock() else { return };
            let mut i = lock(&self.inner);
            i.resent_at = i.resent_at.min(now_s); // the clock was set back: the wait does not grow by it
            if now_s < i.resent_at + RESEND_SECONDS {
                return;
            }
            i.resent_at = now_s;
            let sent = || i.activity.items.iter().filter(|x| x.kind == "sent");
            let mut due: Due = sent()
                .filter(|x| x.status.is_pending())
                .filter_map(|x| {
                    let deadline = x
                        .faucet_invoice_expires_at
                        .or_else(|| x.faucet_invoice.as_ref().map(|_| x.time.saturating_add(900)));
                    Some((x.id.clone()?, x.raw.clone()?, x.nonce, deadline))
                })
                .collect();
            due.sort_by_key(|(_, _, n, _)| n.unwrap_or(u64::MAX));
            let mut pending_counts = std::collections::HashMap::new();
            for n in sent().filter(|x| x.status.is_pending()).filter_map(|x| x.nonce) {
                *pending_counts.entry(n).or_insert(0) += 1;
            }
            let mut open_counts = std::collections::HashMap::new();
            for n in sent()
                .filter(|x| x.status.is_pending() || matches!(x.status, Status::InBlock(_)) && x.raw.is_some())
                .filter_map(|x| x.nonce)
            {
                *open_counts.entry(n).or_insert(0) += 1;
            }
            (
                due,
                pending_counts,
                open_counts,
                tip.is_none_or(|t| sent().filter_map(|x| x.height).any(|h| t < h))
                    || self.behind_last_look(&i.activity, addr, st),
            )
        };
        let eyes = tracker::Eyes {
            client: c,
            local,
            p: &self.p,
        };
        let mut refused = vec![];
        let mut expired_released_nonces = std::collections::HashSet::<u64>::new();
        let drop_nonce = |counts: &mut std::collections::HashMap<u64, usize>, n: u64| {
            if let Some(cnt) = counts.get_mut(&n) {
                *cnt = cnt.saturating_sub(1);
            }
        };
        let has_in_range = |counts: &std::collections::HashMap<u64, usize>, lo: u64, hi: u64| {
            counts.iter().any(|(&m, &cnt)| cnt > 0 && m >= lo && m < hi)
        };
        for (k, raw, n, inv_exp) in due {
            // Never freshly rebroadcast a faucet rocket payment after its invoice payment window has ended
            // (re-sample the clock per item so an earlier slow node call cannot cross a later deadline).
            // Tracker continues watching any transaction already submitted, and if the node has no record
            // of the expired send we release the nonce via a soft refusal (`refused_over_number`) so
            // later ordinary sends never stall behind a dead nonce while still correcting if it lands.
            // A pool that cannot look ids up never says "unknown": there half an hour after the deadline is enough.
            if let Some(exp) = inv_exp.filter(|&exp| now() >= exp) {
                let nowhere = |r: Result<tracker::Answer, tracker::Fail>, unused: bool| match r {
                    Ok(a) => a == tracker::Answer::Unknown,
                    Err(tracker::Fail::NoCall) => unused && now() >= exp.saturating_add(1800),
                    Err(_) => false,
                };
                if !behind {
                    if let Some(n) = n {
                        if let Ok(now_nonce) = c.account(addr).map(|a| a.nonce) {
                            if tip.is_some_and(|t| nowhere(eyes.ask(&k, t), now_nonce == n)) {
                                let code = if now_nonce > n {
                                    Some("nonce_used_elsewhere")
                                } else if now_nonce == n {
                                    Some("invoice_expired")
                                } else if !has_in_range(&pending_counts, now_nonce, n) {
                                    Some("E_TX_NONCE")
                                } else {
                                    None
                                };
                                if let Some(code) = code {
                                    drop_nonce(&mut pending_counts, n);
                                    drop_nonce(&mut open_counts, n);
                                    expired_released_nonces.insert(n);
                                    refused.push((k, code.to_string()));
                                }
                            }
                        }
                    }
                }
                continue;
            }
            let Ok(bytes) = goose_rules::codec::from_hex(&raw) else { continue };
            // a node that cannot answer now is asked again next time
            let Ok(r) = c.post_tx(&bytes) else { continue };
            let SendReply::Refused(code) = send_reply(&r, &k) else { continue };
            if behind {
                continue;
            }
            let Some(n) = n else { continue };
            if code == "E_TX_NONCE" {
                // The node says this number is wrong for the account. That can be because the send itself
                // landed (after this tick read the account, or in a block not yet looked at): the account is
                // read again, and the node is asked where the send is. A refusal needs the node's own lookup
                // to find the send nowhere, and either
                // - the account has used the number, and no lower number of this wallet is still open (another
                //   send took it), or
                // - the account is below the number, and no number of this wallet from the account's up to this
                //   one is still open (a gap that nothing of this wallet fills: a send in between was refused).
                let Ok(now_nonce) = c.account(addr).map(|a| a.nonce) else { continue };
                let (code, free) = if now_nonce > n {
                    ("nonce_used_elsewhere", !has_in_range(&open_counts, 0, n))
                } else if now_nonce < n {
                    ("E_TX_NONCE", !has_in_range(&open_counts, now_nonce, n))
                } else {
                    continue;
                };
                if free && tip.is_some_and(|t| eyes.ask(&k, t).is_ok_and(|a| a == tracker::Answer::Unknown)) {
                    if code == "E_TX_NONCE"
                        && expired_released_nonces.iter().any(|&m| m >= now_nonce && m < n)
                    {
                        drop_nonce(&mut pending_counts, n);
                        drop_nonce(&mut open_counts, n);
                        expired_released_nonces.insert(n);
                    }
                    refused.push((k, code.to_string()));
                }
            } else if n >= nonce {
                // another reason, for a send whose number is still free: the node refuses it
                refused.push((k, code.to_string()));
            }
        }
        if refused.is_empty() {
            return;
        }
        // not while a send is made: it would miss the refusal
        let _one = lock(&self.sending);
        let mut refused_invoices = Vec::new();
        let mut i = lock(&self.inner);
        for (id, code) in &refused {
            for x in i
                .activity
                .items
                .iter_mut()
                .filter(|x| x.id.as_deref() == Some(id.as_str()))
            {
                if x.status.is_pending() {
                    x.status = Status::Refused(code.clone());
                    if !x.status.refused_over_number() {
                        if let Some(inv_id) = x.faucet_invoice.clone() {
                            refused_invoices.push((inv_id, id));
                        }
                    }
                }
            }
        }
        let saved_ok = i.activity.save(&self.cfg.data).is_ok();
        drop(i);
        if saved_ok {
            for (inv_id, txid) in refused_invoices {
                self.faucet.forget_paid_invoice(&inv_id, txid);
            }
        }
        for (id, code) in refused {
            self.event("refused", json!({"id": id, "code": code}));
        }
    }

    /// Offers the sends on their way again at the next tick instead of after the minute. For tests.
    pub fn offer_sends_again_now(&self) {
        lock(&self.inner).resent_at = 0;
    }

    /// Mining is on the backup goose pool from now on, as after the main pool's minute of silence. For tests.
    pub fn set_on_backup_pool(&self) {
        let mut i = lock(&self.inner);
        i.pool_switch.on_backup = true;
        i.pool_health.set_backup(true);
    }

    /// Changes the wall-clock seconds seen by `pool.health`. For tests.
    pub fn set_pool_health_time(&self, at: u64) {
        lock(&self.inner).pool_health.test_time = Some(at);
    }

    /// Points the science look at another control port than BOINC's own. For tests: a test run must
    /// never change the GPU mode of a real BOINC on the PC that runs it.
    ///
    /// Also drops the wallet's own client that `Bundle::find` found (on Linux, the distribution's): a
    /// test must not start a real one. A test that wants a stand-in for it calls `set_science_bundle` after this.
    pub fn set_science_port(&self, port: u16) {
        let mut s = lock(&self.science);
        s.port = Some(port);
        s.bundle = None;
    }

    /// Saves key file copies in the first of `dirs` that takes them, instead of the person's own folders. For tests.
    pub fn set_copy_dirs(&self, dirs: Vec<PathBuf>) {
        *lock(&self.copy_dirs) = dirs;
    }

    /// Uses another `boinccmd` than the installed one. For tests (a stand-in that records its calls).
    pub fn set_science_boinccmd(&self, exe: std::path::PathBuf) {
        lock(&self.science).boinccmd = Some(exe);
    }

    /// How long the bundled client may stay silent before the wallet ends it (tests: less than a minute).
    pub fn set_science_start_wait(&self, t: std::time::Duration) {
        lock(&self.science).start_wait = Some(t);
    }

    /// How long a bundled client just started may take to answer for the first time (tests: less than 5 minutes).
    pub fn set_science_first_wait(&self, t: std::time::Duration) {
        lock(&self.science).first_wait = Some(t);
    }

    /// Looks for an installed BOINC's Kessler account file in these folders only. For tests: a test run must
    /// never read the account of a real BOINC on the PC that runs it.
    pub fn set_installed_dirs(&self, dirs: Vec<std::path::PathBuf>) {
        lock(&self.science).installed_dirs = Some(dirs);
    }

    /// Uses a stand-in for the bundled BOINC (tests): the stand-in programs are not checked against the pinned hashes.
    pub fn set_science_bundle(&self, b: crate::bundle::Bundle) {
        lock(&self.science).bundle = Some(b);
    }

    /// Makes a sign-in or sign-out look as if one were running, or ends that (tests).
    #[doc(hidden)]
    pub fn account_hold_for_test(&self, busy: bool) {
        self.account.state.lock().unwrap_or_else(|e| e.into_inner()).phase = if busy { "working" } else { "" };
    }

    /// Another site than kesslerathome.org for sign-in and the team join (tests).
    pub fn set_science_web(&self, w: Arc<dyn crate::kessler::Web>) {
        self.account.set_web(w);
    }

    /// Stops what runs below the wallet (its own node, the light member) and nothing else: the settings
    /// and BOINC's GPU are left as they are. `--check` ends here.
    pub fn stop_engines(&self) {
        if let Some(l) = self.light() {
            l.stop();
        }
        if let Some(f) = self.full() {
            f.stop();
        }
    }

    /// Closing the window leaves the wallet running in the tray (Settings: `keep_in_tray`, on by default).
    pub fn keep_in_tray(&self) -> bool {
        lock(&self.inner).settings.keep_in_tray
    }

    /// The screens' language (Settings: `language`): the tray menu's words follow it.
    pub fn language(&self) -> String {
        lock(&self.inner).settings.language.clone()
    }

    /// True once, the first time the window closes to the tray: the screens then say, in a toast, that the wallet
    /// is still running and how to quit it. Saved at once, so it is never asked a second time.
    pub fn tray_hint_due(&self) -> bool {
        let mut i = lock(&self.inner);
        if i.settings.tray_hint_seen {
            return false;
        }
        i.settings.tray_hint_seen = true;
        let _ = i.settings.save(&self.cfg.data);
        true
    }

    /// The update is in place and the wallet is idle (see [`restart_ok`]): time to restart into it.
    pub fn restart_due(&self) -> bool {
        !self.closed.load(Ordering::SeqCst) && self.update.restart_wanted() && self.restart_safe()
    }

    /// The program may end and start again now: nothing the person has is lost by it, and nothing they left running
    /// would wait for them.
    pub fn restart_safe(&self) -> bool {
        self.restart_hold().is_some()
    }

    /// [`Backend::restart_safe`] for the restart itself: while the answer is kept, no send can begin.
    pub fn restart_hold(&self) -> Option<MutexGuard<'_, ()>> {
        if self.key_file_state() != KeyFile::Good {
            return None; // a restart would drop the last copy of the key (or nobody can tell right now)
        }
        let no_send = self.sending.try_lock().ok()?;
        let (sending, open) = {
            let i = lock(&self.inner);
            (i.activity.items.iter().any(|x| x.kind == "sent" && x.status.is_pending()), i.keys.is_some())
        };
        restart_ok(true, sending, open && self.key_protected()).then_some(no_send)
    }

    /// Whether the original `--pool` still applies on restart.
    #[cfg(feature = "gui")]
    pub(crate) fn keep_run_pool_on_restart(&self) -> bool {
        self.edition() == Edition::Full && lock(&self.inner).run_pool.is_some()
    }

    /// The program a restart starts: where the update was put.
    pub fn restart_program(&self) -> Option<PathBuf> {
        self.update.program()
    }

    /// The new program would not start at the restart: put the old one back ([`crate::update::Updater::put_back_after_failed_start`]).
    pub fn put_back_after_failed_start(&self) -> bool {
        self.update.put_back_after_failed_start()
    }

    /// Quits for a restart into an update: notes whether mining and science were on (`restart.json`, read by the next
    /// start: a wallet that was mining and has no password opens there and mines on), then quits as [`Backend::close`]
    /// does, science stopped first. Science is noted as on only when this quit is what stopped it: a stop the person made
    /// in BOINC Manager stays theirs (#213).
    pub fn close_for_restart(&self) {
        let (mining, science) = {
            let i = lock(&self.inner);
            // mining that the schedule's Rest stopped is given back after the restart too
            let mining = i.keys.is_some() && (i.mining_on || i.rest_stopped);
            (mining, i.settings.gpu_on && i.settings.paused_until == 0)
        };
        let stopped_it = self.shut(false);
        let note = json!({"time": now(), "mining": mining, "science": science && stopped_it});
        let _ = goose_update::save(&self.cfg.data.join(RESTART_FILE), (note.to_string() + "\n").as_bytes());
    }

    /// The wallet quits: science is stopped first and for good, then the settings are saved, then the engines
    /// stop. Done within a few seconds (the science part within 4, `science::Watch::stop`), as Windows allows at
    /// log-off and shutdown. Closing twice is harmless.
    pub fn close(&self) {
        self.shut(false);
    }

    /// The window's own thread crashed: everything stops as [`Backend::close`] stops it, but the folder keeps its
    /// mark of a run that did not end by a quit, so the next start turns nothing on by itself (#158).
    pub fn close_after_crash(&self) {
        self.shut(true);
    }

    /// The person quit on purpose (not a crash or an error exit): this start of an updated program was fine.
    pub fn quit_ok(&self) {
        self.update.quit_ok();
    }

    /// [`Backend::close`]; true when its stop is what stopped science (`science::Watch::stop`). `crashed`: this
    /// is no quit, so the mark of a running wallet stays in the settings for the next start to find.
    fn shut(&self, crashed: bool) -> bool {
        // first, so that a tick that comes after this line cannot give the GPU back
        self.closed.store(true, Ordering::SeqCst);
        // a look at BOINC in progress gives up at once, so the stop below does not wait behind it
        self.science_abort.store(true, Ordering::SeqCst);
        self.account.cancel.store(true, Ordering::SeqCst);
        lock(&self.throttle).release(); // thawed before BOINC is asked to stop
        let mut held = lock(&self.inner).settings.science_held;
        let stopped_it = self.science_availability.disabled_reason().is_none() && lock(&self.science).stop(&mut held);
        let mut i = lock(&self.inner);
        i.settings.science_held = held;
        if !crashed {
            i.settings.running = false; // a quit: the next start is not one after a crash
        }
        let _ = i.settings.save(&self.cfg.data);
        drop(i);
        self.faucet.on_close();
        self.stop_engines();
        stopped_it
    }
}

/// What the chain's science entry for this wallet says (08 §10.4): the Kessler user paying it, and
/// whether a move of that account is under way that this wallet did not ask for. A move to the wallet
/// the person named (`allowed`, an address in lower case) is theirs: no keep records for it.
pub fn link_view(science: Option<&Value>, allowed: &str) -> (Option<u32>, bool) {
    let paid_by = science
        .and_then(|s| s["user_id"].as_str())
        .and_then(|u| u.parse::<u32>().ok());
    let move_to = science.and_then(|s| s["move_to"].as_str()).map(str::to_ascii_lowercase);
    let moving = science.is_some_and(|s| !s["move_to"].is_null())
        && (allowed.is_empty() || move_to.as_deref() != Some(allowed));
    (paid_by, moving)
}

/// The paying user is moving to the person's own other wallet, as allowed: once the move is done, this wallet is
/// free for another user.
fn link_leaves(science: Option<&Value>, paid_by: Option<u32>, moving: bool) -> bool {
    paid_by.is_some() && !moving && science.is_some_and(|s| !s["move_to"].is_null())
}

/// A move of the science pay is waiting and the wallet is locked: what is true then, and what to do.
pub const MOVE_WHILE_LOCKED: &str = "Someone who knows your Kessler@Home password asked to move your science pay to \
another wallet. This wallet cannot cancel it while it is locked. Open it now and keep it open until this warning is \
gone, then change your Kessler password. A move that is not cancelled is made about 7 days after it was asked for.";

const NO_WALLET: &str = "there is no wallet yet";
/// Why no other wallet is made or taken in while the one of this run has lost its key file.
const KEY_FILE_GONE: &str = "the wallet that was open here still holds its key, but its key file is gone from this PC: \
put the key file back first. No other wallet was made. To start another wallet all the same, make sure the 24 words of \
this one are on paper, then quit the wallet and open it again.";

/// The key file on the disk, next to the text this run keeps of it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum KeyFile {
    /// It is there as this run knows it, or no wallet was opened in this run.
    Good,
    Gone,
    /// Something is there, but damaged or another file.
    Wrong,
    /// It cannot be looked at right now (another program holds it, a network drive).
    Unknown,
}

impl KeyFile {
    fn to_json(self) -> Value {
        json!({"gone": self == KeyFile::Gone, "wrong": self == KeyFile::Wrong})
    }
}

/// Wipes every string value inside a parsed JSON tree in place before drop.
fn zeroize_json(v: &mut Value) {
    match v {
        Value::String(s) => s.zeroize(),
        Value::Array(arr) => arr.iter_mut().for_each(zeroize_json),
        Value::Object(map) => map.values_mut().for_each(zeroize_json),
        _ => {}
    }
}

/// The same bytes, or the same JSON with other blanks or line ends: it opens the same way.
fn same_json(a: &[u8], b: &[u8]) -> bool {
    if a == b {
        return true;
    }
    let Ok(mut va) = serde_json::from_slice::<Value>(a) else {
        return false;
    };
    let Ok(mut vb) = serde_json::from_slice::<Value>(b) else {
        zeroize_json(&mut va);
        return false;
    };
    let eq = va == vb;
    zeroize_json(&mut va);
    zeroize_json(&mut vb);
    eq
}

pub const PASSPHRASE_WARNING: &str = "With a passphrase, the 24 words restore this wallet only together with the same \
passphrase. Nobody can recover a forgotten passphrase: forgetting it means losing access for good.";

#[cfg(test)]
mod words_tests {
    use super::refusal_words;
    use goose_rules::errors::Code;

    #[test]
    fn a_refused_send_is_told_in_words() {
        for c in [Code::ETxFunds, Code::ETxAmount, Code::ETxFee, Code::ETxAddr, Code::ETxNonce, Code::ETxKey, Code::ETxSig] {
            let w = refusal_words(c.as_str());
            assert!(!w.contains("E_"), "{w}");
        }
        assert_eq!(refusal_words("E_NEW_THING"), "the node refused it (E_NEW_THING)");
    }
}

/// `science.status`'s `team_state` read from the team name the BOINC client reports for Kessler@Home. A run
/// that has tried no join reads it here, so the Science screen does not wait on a join that never comes (#38).
fn team_from_client(team_name: &str) -> &'static str {
    let t = team_name.trim();
    if t.is_empty() {
        "unknown" // the client has not heard from the project yet: it says nothing either way
    } else if t.eq_ignore_ascii_case(crate::kessler::TEAM_NAME) {
        "joined"
    } else {
        "not joined"
    }
}

#[cfg(test)]
mod early_start_tests {
    use super::{Backend, Config, Edition};
    use crate::update::{Sources, Updater};
    use goose_update::{Launch, Version, MAX_START_TRIES};
    use std::path::{Path, PathBuf};

    /// A data folder with version 1.0.1 just put in place by an update, and 1.0.0 beside it as the way back.
    fn updated(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("goose-early-start-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("goosecoin-wallet"), b"program 1.0.1").unwrap();
        std::fs::write(dir.join("goosecoin-wallet.prev"), b"program 1.0.0").unwrap();
        let mut l = Launch::default();
        l.installed(Version(1, 0, 1));
        std::fs::write(dir.join("launch.json"), l.to_bytes()).unwrap();
        dir
    }

    fn launch(dir: &Path) -> Launch {
        Launch::from_bytes(&std::fs::read(dir.join("launch.json")).unwrap())
    }

    fn program(dir: &Path) -> Vec<u8> {
        std::fs::read(dir.join("goosecoin-wallet")).unwrap()
    }

    /// Opens the wallet as version 1.0.1 with updates on, in a way that fails; the words of the failure.
    fn failed_open(dir: &Path, net: &str, edition: Edition, save: bool) -> String {
        failed_open_with(dir, net, Some(edition), save, None)
    }

    fn failed_open_with(dir: &Path, net: &str, edition: Option<Edition>, save: bool, run_pool: Option<String>) -> String {
        let cfg = Config {
            edition,
            data: dir.to_path_buf(),
            net: net.into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec!["http://127.0.0.1:1".into()],
            pool_url: None,
            allow_private_peers: false,
        };
        let updater = |data: &Path, count_start: bool| {
            let src = Sources { package: Some("goosecoin-wallet-test".into()), ..Sources::official() };
            Updater::with_launch(data.to_path_buf(), src, Some(dir.join("goosecoin-wallet")), "1.0.1", true, count_start)
        };
        let r = Backend::open_from_with_faucet(cfg, save, updater, None, run_pool, false, super::Platform::current());
        r.err().expect("this open fails")
    }

    /// An update that fails while the wallet opens, before there is a window: each such start counts, so after
    /// its tries the old program is back (and not a wallet that never opens again).
    #[test]
    fn an_update_that_fails_as_the_wallet_opens_is_put_back() {
        let dir = updated("back");
        // the wallet's own values, its pool and its proxy: each fails at another place
        let e = failed_open(&dir, "no-such-network", Edition::Mini, true);
        assert_eq!(launch(&dir).starts, 1, "{e}");
        let e = failed_open(&dir, "goosecoin-3-test", Edition::Mini, true);
        assert!(e.contains("needs a goose pool"), "{e}");
        assert_eq!(launch(&dir).starts, 2);
        std::fs::write(dir.join("settings.json"), r#"{"proxy": "no proxy at all"}"#).unwrap();
        let e = failed_open(&dir, "goosecoin-3-test", Edition::Full, true);
        assert!(e.contains("proxy"), "{e}");
        assert_eq!(launch(&dir).starts, MAX_START_TRIES);
        assert_eq!(program(&dir), b"program 1.0.1", "it still had a try left");
        failed_open(&dir, "goosecoin-3-test", Edition::Mini, true);
        assert_eq!(program(&dir), b"program 1.0.0");
        assert_eq!(launch(&dir).refused, [Version(1, 0, 1)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A mistyped `--pool` says nothing about the update: a light start refuses it, however often, and counts nothing.
    #[test]
    fn a_mistyped_pool_never_puts_an_update_back() {
        let dir = updated("typo");
        std::fs::write(dir.join("settings.json"), r#"{"pool_url": "https://pool.example.org"}"#).unwrap();
        for edition in [None, Some(Edition::Mini)].repeat(MAX_START_TRIES as usize) {
            let e = failed_open_with(&dir, "goosecoin-3-test", edition, true, Some("htp:/not a pool".into()));
            assert!(e.contains("--pool cannot be used"), "{e}");
        }
        assert_eq!(launch(&dir).starts, 0);
        assert_eq!(program(&dir), b"program 1.0.1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--check` is no start, also when it fails: nothing is counted and nothing is put back.
    #[test]
    fn a_look_that_fails_counts_nothing() {
        let dir = updated("look");
        for _ in 0..MAX_START_TRIES + 2 {
            failed_open(&dir, "goosecoin-3-test", Edition::Mini, false);
        }
        assert_eq!(launch(&dir).starts, 0);
        assert_eq!(program(&dir), b"program 1.0.1");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod team_state_tests {
    use super::team_from_client;

    #[test]
    fn the_team_the_client_reports_decides_when_no_join_was_tried() {
        assert_eq!(team_from_client("GOOSECOIN"), "joined");
        assert_eq!(team_from_client(" goosecoin "), "joined");
        assert_eq!(team_from_client("Another team"), "not joined");
        assert_eq!(team_from_client(""), "unknown");
    }
}

#[cfg(test)]
mod science_platform_tests {
    use super::{lock, now, Backend, Config, Edition, Platform, Settings, RESTART_FILE};
    use crate::kessler::{Page, Web};
    use crate::science::Want;
    use serde_json::json;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn data(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("goose-app-science-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    fn open(dir: &Path, platform: Platform) -> Arc<Backend> {
        let cfg = Config {
            edition: Some(Edition::Mini),
            data: dir.to_path_buf(),
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec![],
            pool_url: Some("http://127.0.0.1:9".into()),
            allow_private_peers: true,
        };
        let b = Backend::open_from_with_faucet(cfg, true, Backend::default_updater, None, None, false, platform)
            .unwrap();
        b.set_science_port(9);
        b.set_science_boinccmd(dir.join("missing-boinccmd"));
        b.set_installed_dirs(vec![dir.to_path_buf()]);
        b
    }

    #[test]
    fn mac_rejects_every_science_start_before_settings_or_account_work() {
        let dir = data("mac-start");
        let b = open(&dir, Platform::MacOs);
        let info = b.call("app.info", &json!({}));
        let reason = info["science_disabled_reason"].as_str().unwrap();
        assert_eq!(reason, "Science is unavailable on macOS.");
        let settings = fs::read(dir.join("settings.json")).unwrap();
        for (name, args) in [
            ("science.set", json!({"gpu": "on", "gpu_pct": 50})),
            ("science.set", json!({"pause_hours": 0, "gpu_pct": 50})),
            ("science.set", json!({"gpu": "off", "pause_hours": 0})),
            ("science.sign_in", json!({})),
            ("science.create_account", json!({})),
            ("science.sign_in_key", json!({})),
            ("science.use_installed_account", json!({})),
            ("science.join_team", json!({})),
            ("science.sign_out", json!({})),
        ] {
            let reply = b.call(name, &args);
            assert_eq!(reply["ok"], false, "{name}: {reply}");
            assert_eq!(reply["error"], reason, "{name}: {reply}");
        }
        assert_eq!(fs::read(dir.join("settings.json")).unwrap(), settings);
        assert!(b.account.snapshot().phase.is_empty());
        assert!(lock(&b.science).last.is_none());
        assert!(!b.science_resume.load(Ordering::SeqCst));
        b.close();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mac_discards_saved_science_and_can_turn_it_off_and_quit() {
        let dir = data("mac-restart");
        fs::write(dir.join("settings.json"), br#"{"gpu_on":true,"science_held":true}"#).unwrap();
        assert!(Settings::load(&dir).gpu_on);
        fs::write(dir.join(RESTART_FILE), json!({"time": now(), "mining": false, "science": true}).to_string()).unwrap();
        let b = open(&dir, Platform::MacOs);
        assert!(!lock(&b.inner).settings.gpu_on);
        assert!(!Settings::load(&dir).gpu_on);
        assert!(!b.science_needs_cpu());
        assert!(!b.science_resume.load(Ordering::SeqCst));

        assert_eq!(b.science_step_with(true, true), Want::Off);
        b.science_tick();
        let status = b.call("science.status", &json!({}));
        assert_eq!(status["gpu"], "off");
        assert_eq!(status["client"], "none");
        assert_eq!(status["note"], "Science is unavailable on macOS.");
        assert_eq!(b.call("science.set", &json!({"gpu": "off"}))["ok"], true);
        assert_eq!(b.call("app.quit", &json!({}))["ok"], true);
        assert!(b.closed.load(Ordering::SeqCst));
        assert!(lock(&b.science).last.is_none());
        assert!(!lock(&b.science).resume_pending());
        fs::remove_dir_all(dir).unwrap();
    }

    struct OfflineKessler;

    impl Web for OfflineKessler {
        fn get(&self, _: &str, _: Option<&str>) -> Result<Page, String> {
            Err("test site is offline".into())
        }

        fn post(&self, _: &str, _: &str, _: &str) -> Result<Page, String> {
            Err("test site is offline".into())
        }
    }

    #[test]
    fn windows_and_linux_still_accept_science_switches_and_account_jobs() {
        for (name, platform) in [("windows", Platform::Windows), ("linux", Platform::Linux)] {
            let dir = data(name);
            let b = open(&dir, platform);
            let info = b.call("app.info", &json!({}));
            assert_eq!(info["ok"], true);
            assert!(info.get("science_disabled_reason").is_none());
            assert_eq!(b.call("science.set", &json!({"gpu": "on", "pause_on_battery": false}))["gpu"], "on");
            assert!(b.science_needs_cpu());
            assert_eq!(b.call("science.set", &json!({"pause_hours": 1}))["gpu"], "paused");
            assert!(!b.science_needs_cpu());
            assert_eq!(b.call("science.set", &json!({"pause_hours": 0}))["gpu"], "on");
            assert!(b.science_needs_cpu());
            assert_eq!(b.call("science.set", &json!({"gpu": "off"}))["gpu"], "off");
            assert!(!b.science_needs_cpu());

            let missing = dir.join("missing-boinc");
            let blocked = dir.join("blocked");
            fs::write(&blocked, "").unwrap();
            b.set_science_bundle(crate::bundle::Bundle::at(missing.clone(), missing, blocked));
            b.set_science_web(Arc::new(OfflineKessler));
            fs::write(dir.join(format!("account_{}.xml", crate::kessler::HOST)), "<account/>").unwrap();
            for (command, args) in [
                ("science.sign_in", json!({"email": "sample@example.org", "password": "test input"})),
                ("science.create_account", json!({"name": "Sample", "email": "sample@example.org", "password": "test input", "invite": "test"})),
                ("science.sign_in_key", json!({"key": "0".repeat(32)})),
                ("science.use_installed_account", json!({})),
                ("science.join_team", json!({})),
                ("science.sign_out", json!({})),
            ] {
                let reply = b.call(command, &args);
                assert_eq!(reply["ok"], true, "{name}: {command}: {reply}");
                let deadline = Instant::now() + Duration::from_secs(2);
                while b.account.busy() {
                    assert!(Instant::now() < deadline, "{name}: {command} did not finish");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            b.close();
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[cfg(test)]
mod lock_tests {
    use super::{lock, Backend, Config, Edition};
    use goose_node::net::jobs::{Class, JobErr};
    use serde_json::json;
    use std::path::{Path, PathBuf};
    use std::sync::{mpsc, Arc, TryLockError};
    use std::time::{Duration, Instant};

    /// An open wallet without a password; no pool or peer answers it, and it never sees a real BOINC.
    pub(super) fn wallet(edition: Edition, name: &str) -> (Arc<Backend>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("goose-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let b = Backend::open(Config {
            edition: Some(edition),
            data: dir.clone(),
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec!["http://127.0.0.1:9".into()],
            pool_url: Some("http://127.0.0.1:9".into()),
            allow_private_peers: true,
        })
        .unwrap();
        b.set_science_port(9);
        let made = b.call("wallet.create", &json!({"password": null, "passphrase": null}));
        assert_eq!(made["ok"], true, "{made}");
        (b, dir)
    }

    pub(super) fn done(b: &Backend, dir: &Path) {
        b.stop_engines();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_pool_save_restores_the_run_pool_and_the_saved_choice() {
        let dir = std::env::temp_dir().join(format!("goose-app-pool-save-failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, r#"{"own_node": true, "solo": true}"#).unwrap();
        let run = "http://127.0.0.1:9";
        let cfg = Config {
            edition: None,
            data: dir.clone(),
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec![run.into()],
            pool_url: None,
            allow_private_peers: false,
        };
        let b = Backend::open_with_run_pool(cfg, true, None, Some(run.into())).unwrap();
        b.set_science_port(9);
        lock(&b.inner).pool_name = Some("old-pool".into());
        std::fs::rename(&file, dir.join("settings.before")).unwrap();
        std::fs::create_dir(&file).unwrap();

        assert!(b.set_pool("http://localhost:9").unwrap_err().contains("cannot write"));
        assert!(b.switch(false).unwrap_err().contains("cannot write"));
        let i = lock(&b.inner);
        assert!(i.settings.own_node && i.settings.solo && i.settings.pool_url.is_empty());
        assert_eq!(i.run_pool.as_deref(), Some(run));
        assert_eq!(i.pool_name.as_deref(), Some("old-pool"));
        drop(i);
        assert_eq!(b.edition(), Edition::Full);
        done(&b, &dir);
    }

    /// A mining start that waits for the gate while the wallet locks must find no keys. Not left to luck: the
    /// lock is stopped halfway on the engine, then right before it takes the keys.
    #[test]
    fn locking_keeps_mining_starts_out_until_the_keys_are_gone() {
        let (b, dir) = wallet(Edition::Mini, "lock-gate");
        lock(&b.inner).mining_on = true;

        let engine = lock(&b.engine);
        let locker = {
            let b = b.clone();
            std::thread::spawn(move || b.call("wallet.lock", &json!({})))
        };
        let t = Instant::now();
        while lock(&b.inner).mining_on {
            assert!(t.elapsed() < Duration::from_secs(30), "the lock never turned mining off");
            std::thread::sleep(Duration::from_millis(5));
        }
        // mining is off and the lock waits for the engine: from here it cannot get at the keys either
        let inner = lock(&b.inner);
        drop(engine);
        let mut gate_free = false;
        let t = Instant::now();
        while !gate_free && t.elapsed() < Duration::from_millis(300) {
            gate_free = !matches!(b.mining_gate.try_lock(), Err(TryLockError::WouldBlock));
            std::thread::sleep(Duration::from_millis(5));
        }
        let keys_there = inner.keys.is_some();
        drop(inner);
        let locked = locker.join().unwrap();
        let late = b.apply_mining(true, None);
        let (keys, on) = {
            let i = lock(&b.inner);
            (i.keys.is_some(), i.mining_on)
        };
        done(&b, &dir);
        assert!(keys_there, "the test held the keys in place");
        assert!(!gate_free, "a mining start could run while the keys were still there");
        assert_eq!(locked["ok"], true, "{locked}");
        assert_eq!((keys, on), (false, false));
        assert_eq!(late.unwrap_err(), "the wallet is locked");
    }

    /// Light mode's stop hits a bug: the wallet is locked all the same, and says so.
    #[test]
    fn the_keys_go_also_when_stopping_mining_panics() {
        let (b, dir) = wallet(Edition::Mini, "lock-panic");
        lock(&b.inner).mining_on = true;
        b.light().unwrap().break_set();
        let locked = b.call("wallet.lock", &json!({}));
        let keys = lock(&b.inner).keys.is_some();
        done(&b, &dir);
        assert!(!keys, "the keys stayed in memory");
        assert_eq!(locked["ok"], true, "{locked}");
    }

    /// The wallet's own node is too busy to take the stop: the keys go at once, and a tick of the locked wallet
    /// stops the node as soon as it listens again.
    #[test]
    fn a_node_that_missed_the_locks_stop_is_stopped_by_a_tick() {
        let (b, dir) = wallet(Edition::Full, "lock-busy-node");
        assert_eq!(b.call("settings.set", &json!({"pool_url": ""}))["ok"], true); // mining alone
        let on = b.call("mining.set", &json!({"on": true, "threads": 1}));
        assert_eq!(on["ok"], true, "{on}");
        let f = b.full().unwrap();
        let mining = || f.status()["mining"] == true;
        assert!(mining());

        // one job holds the core thread, and the queue behind it is full
        let ((started, begun), (free, held)) = (mpsc::channel::<()>(), mpsc::channel::<()>());
        let node = f.node.clone();
        let holder = std::thread::spawn(move || {
            node.jobs.call(Class::Control, 60.0, move |_| {
                let _ = started.send(());
                let _ = held.recv();
                Ok(())
            })
        });
        begun.recv_timeout(Duration::from_secs(30)).unwrap();
        while !matches!(f.node.jobs.call(Class::Control, 0.0, |_| Ok(())), Err(JobErr::Busy)) {}
        let locked = b.call("wallet.lock", &json!({}));
        let keys = lock(&b.inner).keys.is_some();
        let missed = mining();
        b.tick(); // still busy: nothing is given up
        drop(free);
        let _ = holder.join();
        let t = Instant::now();
        while mining() && t.elapsed() < Duration::from_secs(10) {
            b.tick();
            std::thread::sleep(Duration::from_millis(20));
        }
        let (still, open) = (mining(), lock(&b.inner).keys.is_some());
        done(&b, &dir);
        assert_eq!(locked["ok"], true, "{locked}");
        assert!(!keys && !open, "the wallet is locked");
        assert!(missed, "the node took the stop: this test showed nothing");
        assert!(!still, "the node went on mining in a locked wallet");
    }

    /// The end of the sign-in the light miner holds.
    fn miner_until(b: &Backend) -> u64 {
        let s = b.light().unwrap().signin().expect("the miner has a sign-in");
        s["expiry"].as_str().unwrap().parse().unwrap()
    }

    /// Mining moves over with the switch, also while the sign-in the miner had is still good for hours.
    #[test]
    fn mining_moves_over_when_the_own_node_is_switched() {
        let (b, dir) = wallet(Edition::Mini, "switch-signin");
        lock(&b.inner).pool_name = Some("testpool".into());
        assert_eq!(b.call("mining.set", &json!({"on": true, "threads": 1}))["ok"], true);
        miner_until(&b);
        assert_eq!(b.call("settings.set", &json!({"own_node": true}))["ok"], true);
        assert!(b.full().unwrap().status().get("member").is_some_and(|m| m.is_object()), "the own node does not mine for the pool");
        assert_eq!(b.call("settings.set", &json!({"own_node": false}))["ok"], true);
        miner_until(&b);
        done(&b, &dir);
    }

    /// A bug report signs the wallet in for itself: the miner still gets its own new sign-in in time.
    #[test]
    fn a_report_does_not_put_off_the_miners_new_sign_in() {
        let (b, dir) = wallet(Edition::Mini, "report-signin");
        lock(&b.inner).pool_name = Some("testpool".into());
        let on = b.call("mining.set", &json!({"on": true, "threads": 1}));
        assert_eq!(on["ok"], true, "{on}");
        assert_eq!(miner_until(&b), lock(&b.inner).signin_until);

        // the miner's sign-in is five and a half hours old
        let old = super::now() + 1800;
        let keys = b.keys().unwrap();
        b.light().unwrap().update_signin(super::signin::sign_in(&b.p, &keys, "testpool", old).unwrap());
        lock(&b.inner).signin_until = old;
        // no pool is there, so the report fails; it has signed all the same
        let r = b.call("report.send", &json!({"text": "something broke"}));
        let kept = lock(&b.inner).signin_until;
        b.tick();
        let (miner, wallet) = (miner_until(&b), lock(&b.inner).signin_until);
        done(&b, &dir);
        assert_eq!(r["ok"], false, "{r}");
        assert_eq!(kept, old, "the report moved the miner's renewal");
        assert!(miner > old, "the miner kept the sign-in that runs out");
        assert_eq!(miner, wallet);
    }

    /// The wallet's own node is too busy to take a new sign-in: that one does not count, and a later tick brings another.
    #[test]
    fn a_sign_in_the_node_did_not_take_is_brought_again() {
        let (b, dir) = wallet(Edition::Full, "signin-busy-node");
        lock(&b.inner).pool_name = Some("testpool".into());
        let on = b.call("mining.set", &json!({"on": true, "threads": 1}));
        assert_eq!(on["ok"], true, "{on}");
        let f = b.full().unwrap();
        assert_eq!(f.status()["member"]["signin_expiring"], false);

        let ((started, begun), (free, held)) = (mpsc::channel::<()>(), mpsc::channel::<()>());
        let node = f.node.clone();
        let holder = std::thread::spawn(move || {
            node.jobs.call(Class::Control, 60.0, move |_| {
                let _ = started.send(());
                let _ = held.recv();
                Ok(())
            })
        });
        begun.recv_timeout(Duration::from_secs(30)).unwrap();
        while !matches!(f.node.jobs.call(Class::Control, 0.0, |_| Ok(())), Err(JobErr::Busy)) {}
        let missed = b.call("mining.set", &json!({"on": true, "threads": 1}));
        let owed = b.signin_due();
        drop(free);
        let _ = holder.join();
        let t = Instant::now();
        while b.signin_due() && t.elapsed() < Duration::from_secs(10) {
            b.tick();
            std::thread::sleep(Duration::from_millis(20));
        }
        let (still, member) = (b.signin_due(), f.status()["member"]["signin_expiring"].clone());
        done(&b, &dir);
        assert_eq!(missed["ok"], false, "the node took it: this test showed nothing");
        assert!(owed, "a sign-in the node never got counts as handed over");
        assert!(!still, "the node was not given another");
        assert_eq!(member, false);
    }
}

#[cfg(test)]
mod own_node_tests {
    use super::lock_tests::{done, wallet};
    use super::{lock, Backend, Config, Edition};
    use goose_node::core::Core;
    use goose_node::limits::Limits;
    use goose_node::net::jobs::Class;
    use goose_node::Fault;
    use goose_rules::bigint::U512;
    use goose_rules::params::Params;
    use goose_rules::pow;
    use serde_json::{json, Value};
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// A write to the node's store fails once, as on a disk that is full for a moment.
    fn fault(b: &Backend, words: &str) {
        let words = words.to_string();
        let r = b.full().unwrap().node.job(Class::Control, 30.0, move |_| Err::<(), _>(Fault(words)));
        assert!(r.is_err());
    }

    fn chain(b: &Backend) -> Value {
        let v = b.call("chain.status", &json!({}));
        assert_eq!(v["ok"], true, "{v}");
        v
    }

    const FULL_DISK: &str = "a state file cannot be written: No space left on device (os error 28)";

    #[test]
    fn a_node_stopped_by_a_disk_error_starts_again_after_a_pause_and_mines_on() {
        let (b, dir) = wallet(Edition::Full, "fault");
        assert_eq!(b.call("settings.set", &json!({"pool_url": ""}))["ok"], true); // mining alone
        assert_eq!(b.call("mining.set", &json!({"on": true, "threads": 1}))["ok"], true);
        let first = b.full().unwrap();
        fault(&b, FULL_DISK);
        b.tick();
        let c = chain(&b);
        let m = b.call("mining.status", &json!({}));
        let down = b.full().is_none();
        let t = Instant::now();
        while b.full().is_none() && t.elapsed() < Duration::from_secs(60) {
            b.tick();
            std::thread::sleep(Duration::from_millis(100));
        }
        let waited = t.elapsed();
        let (now, after) = (b.full(), chain(&b));
        let mines = now.as_ref().is_some_and(|f| f.status()["mining"] == true);
        done(&b, &dir);
        assert!(down, "the wallet went on with a node that its store stopped");
        assert!(c["trouble"]["text"].as_str().unwrap().contains(FULL_DISK), "{c}");
        assert_eq!((c["trouble"]["running"].as_bool(), c["trouble"]["renew"].as_bool()), (Some(false), Some(false)), "{c}");
        assert_eq!((m["on"].as_bool(), m["state"].as_str()), (Some(true), Some("waiting for the chain")), "{m}");
        assert!(waited > Duration::from_secs(5), "no pause: {waited:?}");
        assert!(now.is_some_and(|f| !Arc::ptr_eq(&f, &first)), "the node never started again");
        assert!(mines, "mining did not go on");
        // the reason stays on the screen for a while after the node runs again
        assert_eq!(after["trouble"]["running"], true, "{after}");
        assert_eq!(after["trouble"]["text"], c["trouble"]["text"]);
    }

    /// The pause is over.
    fn due(b: &Backend) {
        let mut a = lock(&b.again);
        assert!(a.at.is_some(), "no start is planned");
        a.at = Some(Instant::now());
    }

    fn trouble(b: &Backend) -> Value {
        chain(b)["trouble"].clone()
    }

    #[test]
    fn the_pauses_grow_and_a_node_that_runs_well_is_forgotten() {
        let (b, dir) = wallet(Edition::Full, "pauses");
        const MALFORMED: &str = "the store failed: database disk image is malformed";
        for (n, pause) in [10, 30, 60, 120, 300, 300].into_iter().enumerate() {
            fault(&b, MALFORMED);
            b.tick();
            let t = trouble(&b);
            let retry = t["retry"].as_u64().unwrap();
            assert!(retry <= pause && retry + 5 > pause, "failure {n}: {t}");
            // one failure can pass; a node that keeps failing over its store may get a new folder
            assert_eq!(t["renew"], n > 0, "failure {n}: {t}");
            b.tick();
            assert!(b.full().is_none(), "it started before the pause was over");
            due(&b);
            b.tick();
            let t = trouble(&b);
            assert_eq!((t["running"].as_bool(), &t["retry"]), (Some(true), &Value::Null), "{t}");
        }
        // the person's word also counts while the node runs again, and nothing else changes the folder
        let kept = b.call("node.renew", &json!({}));
        assert_eq!(kept["ok"], true, "{kept}");
        assert!(std::path::Path::new(kept["kept"].as_str().unwrap()).join("goosenode.sqlite3").exists());
        assert_eq!(trouble(&b), Value::Null);

        fault(&b, FULL_DISK);
        b.tick();
        due(&b);
        b.tick();
        b.tick();
        assert_eq!(trouble(&b)["running"], true, "too soon to call it well");
        let Some(long_ago) = Instant::now().checked_sub(super::WELL_AFTER) else { return done(&b, &dir) };
        lock(&b.again).up = Some(long_ago);
        b.tick();
        assert_eq!(trouble(&b), Value::Null);
        assert_eq!(lock(&b.again).failures, 0);
        done(&b, &dir);
    }

    #[test]
    fn light_mode_chosen_again_ends_the_reason_of_a_failed_switch() {
        let (b, dir) = wallet(Edition::Mini, "switch-back");
        std::fs::create_dir_all(dir.join("node")).unwrap();
        std::fs::write(dir.join("node").join("goosenode.sqlite3"), b"this is not a database ".repeat(400)).unwrap();
        assert_eq!(b.call("settings.set", &json!({"own_node": true}))["ok"], false);
        assert_ne!(b.call("settings.get", &json!({}))["node_trouble"], Value::Null);
        assert_eq!(b.call("settings.set", &json!({"own_node": false}))["node_trouble"], Value::Null);
        done(&b, &dir);
    }

    #[test]
    fn a_start_that_had_to_wait_does_not_count_as_a_store_failure() {
        // the folder is still in use as the wallet opens: the node starts later, and then its store fails once
        let (b, dir) = wallet(Edition::Full, "waited");
        b.stop_engines();
        drop(b);
        let held = std::fs::OpenOptions::new().read(true).append(true).open(dir.join("node").join("node.lock")).unwrap();
        held.try_lock().unwrap();
        let b = Backend::open(Config {
            edition: Some(Edition::Full),
            data: dir.clone(),
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec!["http://127.0.0.1:9".into()],
            pool_url: Some("http://127.0.0.1:9".into()),
            allow_private_peers: true,
        })
        .unwrap();
        b.set_science_port(9);
        assert_eq!((&trouble(&b)["running"], &trouble(&b)["renew"]), (&Value::Bool(false), &Value::Bool(false)));
        drop(held);
        due(&b);
        b.tick();
        assert!(b.full().is_some());
        for again in [false, true] {
            fault(&b, "the store failed: disk I/O error");
            b.tick();
            assert_eq!(trouble(&b)["renew"], again, "{}", trouble(&b));
            due(&b);
            b.tick();
        }
        done(&b, &dir);
    }

    #[test]
    fn a_node_that_could_not_start_is_tried_again_also_while_the_wallet_is_locked() {
        let (b, dir) = wallet(Edition::Full, "again-locked");
        assert_eq!(b.call("settings.set", &json!({"pool_url": ""}))["ok"], true);
        assert_eq!(b.call("mining.set", &json!({"on": true, "threads": 1}))["ok"], true);
        fault(&b, FULL_DISK);
        b.tick();
        assert_eq!(b.call("wallet.lock", &json!({}))["ok"], true);
        // its folder is in use as the pause ends: the reason on the screen is the new one, and it is tried again
        let held = std::fs::OpenOptions::new().read(true).append(true).open(dir.join("node").join("node.lock")).unwrap();
        held.try_lock().expect("the stopped node let go of its folder");
        due(&b);
        b.tick();
        let t = trouble(&b);
        assert!(t["text"].as_str().unwrap().contains("another wallet or node"), "{t}");
        assert_eq!((t["running"].as_bool(), t["renew"].as_bool()), (Some(false), Some(false)), "{t}");
        drop(held);
        due(&b);
        b.tick();
        let f = b.full().expect("it runs again");
        assert_ne!(f.status()["mining"], true, "a locked wallet mines");
        done(&b, &dir);
    }

    #[test]
    fn a_closed_wallet_or_light_mode_starts_no_node() {
        let (b, dir) = wallet(Edition::Full, "no-again");
        fault(&b, FULL_DISK);
        b.tick();
        assert_eq!(b.call("settings.set", &json!({"own_node": false}))["ok"], true);
        b.tick();
        assert_eq!((b.edition(), b.full().is_none()), (Edition::Mini, true));
        assert_eq!(b.call("settings.get", &json!({}))["node_trouble"], Value::Null);
        assert!(lock(&b.again).at.is_none());

        assert_eq!(b.call("settings.set", &json!({"own_node": true}))["ok"], true);
        fault(&b, FULL_DISK);
        b.tick();
        due(&b);
        b.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        b.tick();
        assert!(b.full().is_none());
        done(&b, &dir);
    }

    /// The node's folder has just opened, so a new one would cure nothing: not offered, and not made.
    #[test]
    fn a_node_that_starts_after_all_keeps_its_folder() {
        let (b, dir) = wallet(Edition::Full, "good-again");
        let node = dir.join("node");
        fault(&b, FULL_DISK);
        b.tick();
        // at the next start the database does not read; at the one after that it does
        let files = ["goosenode.sqlite3", "goosenode.sqlite3-wal", "goosenode.sqlite3-shm"];
        for f in files {
            let _ = std::fs::rename(node.join(f), dir.join(f));
        }
        std::fs::write(node.join(files[0]), b"this is not a database ".repeat(400)).unwrap();
        due(&b);
        b.tick();
        let t = trouble(&b);
        assert_eq!((t["running"].as_bool(), t["renew"].as_bool()), (Some(false), Some(true)), "{t}");
        for f in files {
            let _ = std::fs::rename(dir.join(f), node.join(f));
        }
        due(&b);
        b.tick();
        let t = trouble(&b);
        assert!(t["text"].as_str().unwrap().contains("not a database"), "the reason stays for a while: {t}");
        assert_eq!((t["running"].as_bool(), t["renew"].as_bool()), (Some(true), Some(false)), "{t}");
        let runs = b.full().unwrap();
        assert_eq!(b.call("node.renew", &json!({}))["ok"], false);
        assert!(b.full().is_some_and(|f| Arc::ptr_eq(&f, &runs)) && !dir.join("node-old").exists());
        done(&b, &dir);
    }

    #[test]
    fn trying_again_by_hand_does_not_put_off_the_wallets_own_next_try() {
        let (b, dir) = wallet(Edition::Full, "by-hand");
        fault(&b, FULL_DISK);
        b.tick();
        let held = std::fs::OpenOptions::new().read(true).append(true).open(dir.join("node").join("node.lock")).unwrap();
        held.try_lock().expect("the stopped node let go of its folder");
        for _ in 0..4 {
            assert_eq!(b.call("settings.set", &json!({"own_node": true}))["ok"], false);
            let t = trouble(&b);
            assert!(t["retry"].as_u64().is_some_and(|s| s <= 10), "{t}");
            assert!(t["text"].as_str().unwrap().contains("another wallet or node"), "{t}");
        }
        drop(held);
        due(&b);
        b.tick();
        assert!(b.full().is_some());
        done(&b, &dir);
    }

    /// The wallet did not look while its own node took 150 blocks that it mined alone: more than the node answers at
    /// once over the wire (60, then 30 a second), and still each of them is read.
    #[test]
    fn the_rewards_of_a_long_gap_on_the_own_node_are_mined() {
        let dir = std::env::temp_dir().join(format!("goose-app-long-gap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        // every hash meets this target: no nonce is looked for
        let any = U512::pow2(256).sub(&U512::from_u64(1)).to_decimal();
        let b = Backend::open(Config {
            edition: Some(Edition::Full),
            data: dir.clone(),
            net: "goosecoin-3-test".into(),
            test_params: vec![format!("START_TARGET={any}"), format!("POW_LIMIT={any}")],
            genesis_time: Some(now as i128 - 7200),
            peers: vec!["http://127.0.0.1:9".into()],
            pool_url: Some("http://127.0.0.1:9".into()),
            allow_private_peers: true,
        })
        .unwrap();
        b.set_science_port(9);
        let made = b.call("wallet.create", &json!({"password": null, "passphrase": null}));
        let me = goose_wallet::addr::decode(made["address"].as_str().unwrap()).unwrap();
        b.tick();
        let mined = b.full().unwrap().node.job(Class::Control, 120.0, move |c| {
            for _ in 0..150 {
                let t = c.template(me, &[], c.tip.time + 30, 0)?;
                let block = [t.header.unwrap(), vec![0; 8], t.body.unwrap()].concat();
                c.offer_block(&None, &block, now)?;
            }
            Ok(c.tip.height)
        });
        let t = Instant::now();
        while chain(&b)["height"] != 150 && t.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(100));
        }
        b.tick();
        let a = b.call("wallet.activity", &json!({}));
        done(&b, &dir);
        assert_eq!(mined.unwrap(), 150);
        let has = |kind: &str| a["items"].as_array().unwrap().iter().any(|x| x["kind"] == kind);
        assert!(has("mined") && !has("received"), "{a}");
    }

    /// Five blocks for the test chain of `p`, made by another core in `dir`.
    fn blocks(p: &Arc<Params>, dir: &Path, now: u64) -> Vec<Vec<u8>> {
        std::fs::create_dir_all(dir).unwrap();
        let mut c = Core::open(p.clone(), dir, None, &[], U512::ZERO, Limits::default()).unwrap();
        let mut made = Vec::new();
        for _ in 0..5 {
            let t = c.template([7; 32], &[], c.tip.time + 30, 0).unwrap();
            let mut b = [t.header.unwrap(), vec![0; 8]].concat();
            let target: [u8; 32] = b[50..82].try_into().unwrap();
            let mut nonce = 0u64;
            while !pow::meets_target(&pow::pow_hash(p, &b), &target) {
                nonce += 1;
                b[HEADER - 8..].copy_from_slice(&nonce.to_le_bytes());
            }
            b.extend(t.body.unwrap());
            assert_eq!(c.offer_block(&None, &b, now).unwrap().status, "accepted");
            made.push(b);
        }
        made
    }

    const HEADER: usize = 194;

    /// What the start is for: a block whose body waited for its parent as the disk failed is on no list of the running
    /// node any more, and is connected once the wallet has started the node again.
    #[test]
    fn blocks_left_behind_by_a_disk_error_are_connected_after_the_start() {
        let dir = std::env::temp_dir().join(format!("goose-app-left-behind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let easy = |name: &str, bits: u32| format!("{name}={}", U512::pow2(bits).to_decimal());
        let b = Backend::open(Config {
            edition: Some(Edition::Full),
            data: dir.clone(),
            net: "goosecoin-3-test".into(),
            test_params: vec![easy("START_TARGET", 248), easy("POW_LIMIT", 252)],
            genesis_time: Some(now as i128 - 3600),
            peers: vec!["http://127.0.0.1:9".into()],
            pool_url: Some("http://127.0.0.1:9".into()),
            allow_private_peers: true,
        })
        .unwrap();
        b.set_science_port(9);
        let made = blocks(&b.p, &dir.join("maker"), now);
        let node = dir.join("node");
        let (tell, told) = std::sync::mpsc::channel();
        let r = b.full().unwrap().node.job(Class::Control, 30.0, move |c| {
            c.limits.state_every = 3;
            c.offer_headers(&None, &made.iter().map(|b| b[..HEADER].to_vec()).collect::<Vec<_>>(), now)?;
            let ids: Vec<_> = made.iter().map(|b| c.bid(&b[..HEADER])).collect();
            for i in [3, 2, 1] {
                assert_eq!(c.offer_body(&None, &ids[i], &made[i][HEADER..], now)?.status, "pending_parent");
            }
            // the state file of block 3 cannot be written for a moment
            let name: String = ids[2][..8].iter().map(|x| format!("{x:02x}")).collect();
            let in_the_way = node.join(format!("state-3-{name}.tmp"));
            std::fs::create_dir(&in_the_way).unwrap();
            let failed = c.offer_body(&None, &ids[0], &made[0][HEADER..], now);
            std::fs::remove_dir(&in_the_way).unwrap();
            for b in &made {
                c.offer_block(&None, b, now)?;
            }
            c.tick(now)?;
            tell.send(c.tip.height).unwrap();
            failed.map(|_| ())
        });
        assert!(r.is_err(), "the write did not fail");
        assert_eq!(told.recv().unwrap(), 2, "every block was offered again, and the running node stays where it is");
        b.tick();
        assert!(trouble(&b)["text"].as_str().unwrap().contains("a state file cannot be written"));
        due(&b);
        b.tick();
        let t = Instant::now();
        while chain(&b)["height"] != 5 && t.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let c = chain(&b);
        done(&b, &dir);
        assert_eq!(c["height"], 5, "{c}");
    }
}

#[cfg(test)]
mod faucet_rocket_send_tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};

    mod desktop_rc_recheck {
        include!("recheck_tests.rs");
    }

    mod payment_matrix_fixture {
        include!("payment_matrix_fixture.rs");
    }

    fn test_dir(name: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "goose-backend-faucet-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn read_http(stream: &std::net::TcpStream) -> Option<(String, String, Vec<u8>)> {
        let mut r = BufReader::new(stream.try_clone().ok()?);
        let mut line = String::new();
        r.read_line(&mut line).ok()?;
        let mut parts = line.split_whitespace();
        let method = parts.next()?.to_string();
        let target = parts.next()?.to_string();
        let mut len = 0usize;
        loop {
            let mut h = String::new();
            r.read_line(&mut h).ok()?;
            if h == "\r\n" || h == "\n" || h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
        }
        let mut body = vec![0u8; len];
        if len > 0 {
            r.read_exact(&mut body).ok()?;
        }
        Some((method, target, body))
    }

    fn with_receipt_server(
        reply: impl Fn(&str, &str) -> Option<(&'static str, Value)> + Send + 'static,
        run: impl FnOnce(String),
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            while let Err(std::sync::mpsc::TryRecvError::Empty) = stopped.try_recv() {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                let Some((method, target, _)) = read_http(&stream) else { continue };
                let Some((headers, body)) = reply(&method, &target) else { continue };
                let body = body.to_string();
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        run(url);
        drop(stop);
        server.join().unwrap();
    }

    #[test]
    fn desktop_rc_refusal_receipt_survives_a_deferred_lookup() {
        #[derive(Default)]
        struct Node {
            tip: u64,
            nonce: u64,
            mined: Option<u64>,
            advance_on_lookup: bool,
            lookups: usize,
            posts: usize,
        }

        let net = "goosecoin-3-test";
        let genesis = now() as i128 - 120;
        let params = goose_wallet::params_for(net, &[], Some(genesis)).unwrap();
        let chain = goose_rules::codec::to_hex(&params.chain_id());
        let txid = "ab".repeat(32);
        let target_tx = format!("/api/tx?id={txid}");
        let node = Arc::new(Mutex::new(Node::default()));
        let remote = Arc::clone(&node);
        with_receipt_server(move |method, target| {
            let mut n = lock(&remote);
            let body = if target.starts_with("/api/status") {
                json!({"ok": true, "chain_id": chain, "height": n.tip.to_string(), "tip": format!("{:064x}", n.tip), "time": now().to_string()})
            } else if target.starts_with("/api/account") {
                json!({"ok": true, "balance": "500000000", "nonce": n.nonce.to_string()})
            } else if target == target_tx {
                n.lookups += 1;
                if std::mem::take(&mut n.advance_on_lookup) {
                    n.tip += 1;
                }
                match n.mined {
                    Some(height) => json!({"ok": true, "status": "mined", "height": height.to_string(), "confirmations": (n.tip - height + 1).to_string()}),
                    None => json!({"ok": true, "status": "unknown"}),
                }
            } else {
                n.posts += usize::from(method == "POST" && target == "/api/tx");
                json!({"ok": false, "code": "not_found"})
            };
            Some(("", body))
        }, |url| {
            let keys = Arc::new(Keys::generate(None).unwrap());
            let refused = "refused (E_TX_FUNDS)";
            let mut failures = Vec::new();
            for (case, deferred_tip, next_tip, race, reopen, mined) in [
                ("before deadline", 319, 319, false, false, Some(319)),
                ("at deadline", 320, 320, false, false, Some(320)),
                ("reopen at deadline", 320, 320, false, true, Some(320)),
                ("tip advances during lookup", 320, 321, true, false, Some(321)),
                ("reopen after tip advances during lookup", 320, 321, true, true, Some(321)),
                ("skip the deadline", 319, 321, false, false, Some(319)),
                ("reopen after skipping the deadline", 319, 321, false, true, Some(319)),
                ("still unknown", 320, 321, false, false, None),
            ] {
                *lock(&node) = Node { tip: 200, ..Node::default() };
                let dir = test_dir("refusal-deadline");
                let record = json!({"kind": "sent", "id": txid, "amount": "100", "fee": "1",
                    "other": addr::encode(&[71; 32]), "nonce": "0", "height": null,
                    "time": now().to_string(), "status": refused, "raw": null});
                std::fs::write(dir.join("activity.json"),
                    json!({"items": [record], "seen": null, "totals": {}}).to_string()).unwrap();
                std::fs::write(dir.join("settings.json"), r#"{"start_mining":false}"#).unwrap();
                let open = || {
                    let wallet = Backend::open(Config {
                        edition: Some(Edition::Mini), data: dir.clone(), net: net.into(),
                        test_params: vec![], genesis_time: Some(genesis), peers: vec![],
                        pool_url: Some(url.clone()), allow_private_peers: true,
                    }).unwrap();
                    assert!(!wallet.take_keys(Arc::clone(&keys), Zeroizing::new(String::new()), false));
                    wallet
                };
                let status = |wallet: &Backend| {
                    let activity = wallet.call("wallet.activity", &json!({}));
                    activity["items"].as_array().unwrap().iter().find(|row| row["id"] == txid)
                        .unwrap()["status"].clone()
                };
                let mut wallet = open();
                wallet.tick_once();
                assert_eq!(status(&wallet), refused, "{case}: refusal starts at 200");
                {
                    let mut n = lock(&node);
                    assert_eq!(n.lookups, 1, "{case}: the first lookup starts the window");
                    n.tip = deferred_tip;
                    n.mined = mined;
                    n.advance_on_lookup = race;
                }
                wallet.tick_once();
                assert_eq!(lock(&node).lookups, 2, "{case}: stale account lookup ran");
                assert_eq!(status(&wallet), refused, "{case}: still waiting for the account");
                if reopen {
                    wallet.stop_engines();
                    drop(wallet);
                    wallet = open();
                }
                {
                    let mut n = lock(&node);
                    n.tip = next_tip;
                    n.nonce = u64::from(mined.is_some());
                }
                wallet.tick_once();
                let expected = mined.map_or_else(|| refused.to_owned(), |height| format!("in block {height}"));
                let actual = status(&wallet);
                let lookups = lock(&node).lookups;
                let expected_lookups = if mined.is_some() { 3 } else { 2 };
                println!("{case}: fresh account {actual}, {lookups} lookups");
                if actual != expected || lookups != expected_lookups {
                    failures.push(format!("{case}: expected {expected} and {expected_lookups} lookups, got {actual} and {lookups}"));
                }
                wallet.stop_engines();
                drop(wallet);
                lock(&node).tip += 1;
                let wallet = open();
                wallet.tick_once();
                let actual = status(&wallet);
                println!("{case}: later reopen {actual}, {} lookups", lock(&node).lookups);
                if actual != expected || lock(&node).lookups != expected_lookups {
                    failures.push(format!("{case}: after a later reopen expected {expected} and {expected_lookups} lookups, got {actual} and {}", lock(&node).lookups));
                }
                assert_eq!(lock(&node).posts, 0, "{case}");
                wallet.stop_engines();
                drop(wallet);
                std::fs::remove_dir_all(dir).unwrap();
            }
            assert!(failures.is_empty(), "{}", failures.join("\n"));
        });
    }

    #[test]
    fn desktop_rc_mined_refusal_survives_failed_followups() {
        #[derive(Clone, Copy)]
        enum Reply {
            Mined,
            Unknown,
            Drop,
            Inconsistent,
        }

        let net = "goosecoin-3-test";
        let genesis = now() as i128 - 120;
        let params = goose_wallet::params_for(net, &[], Some(genesis)).unwrap();
        let chain = goose_rules::codec::to_hex(&params.chain_id());
        let txid = "ab".repeat(32);
        let target_tx = format!("/api/tx?id={txid}");
        let posts = Arc::new(AtomicUsize::new(0));
        let remote_posts = Arc::clone(&posts);
        let lookups = Arc::new(AtomicUsize::new(0));
        let remote_lookups = Arc::clone(&lookups);
        // Tip, account number, mined height and the current transaction reply.
        let state = Arc::new(Mutex::new((200u64, 0u64, 0u64, Reply::Unknown)));
        let remote = Arc::clone(&state);
        with_receipt_server(move |method, target| {
            let (tip, nonce, mined, reply) = *lock(&remote);
            let body = if target.starts_with("/api/status") {
                json!({"ok": true, "chain_id": chain, "height": tip.to_string(), "tip": format!("{tip:064x}"), "time": now().to_string()})
            } else if target.starts_with("/api/account") {
                json!({"ok": true, "balance": "500000000", "nonce": nonce.to_string()})
            } else if target == target_tx {
                remote_lookups.fetch_add(1, Ordering::SeqCst);
                match reply {
                    Reply::Mined => json!({"ok": true, "status": "mined", "height": mined.to_string(), "confirmations": (tip - mined + 1).to_string()}),
                    Reply::Unknown => json!({"ok": true, "status": "unknown"}),
                    Reply::Drop => return None,
                    Reply::Inconsistent => json!({"ok": true, "status": "mined", "height": (tip + 1).to_string(), "confirmations": "1"}),
                }
            } else {
                if method == "POST" && target == "/api/tx" {
                    remote_posts.fetch_add(1, Ordering::SeqCst);
                }
                json!({"ok": false, "code": "not_found"})
            };
            Some(("", body))
        }, |url| {
            let keys = Arc::new(Keys::generate(None).unwrap());
            let refused = "refused (E_TX_FUNDS)";
            let mut failures = Vec::new();
            for (case, mined, followup, reopen, legacy, faults, unknown) in [
                ("jump and reopen", 319, 321, true, false, &[Reply::Drop][..], false),
                ("jump in one session", 319, 321, false, false, &[Reply::Drop][..], false),
                ("deadline and reopen", 320, 320, true, false, &[Reply::Drop][..], false),
                ("deadline in one session", 320, 320, false, false, &[Reply::Drop][..], false),
                ("past deadline", 320, 321, false, false, &[Reply::Drop][..], false),
                ("inconsistent reply", 320, 320, false, false, &[Reply::Inconsistent][..], false),
                ("two drops", 319, 321, false, false, &[Reply::Drop, Reply::Drop][..], false),
                ("candidate 3 retry on disk", 319, 321, true, true, &[Reply::Drop, Reply::Drop][..], false),
                ("unknown after mining", 319, 321, true, false, &[][..], true),
            ] {
                *lock(&state) = (200, 0, 0, Reply::Unknown);
                lookups.store(0, Ordering::SeqCst);
                let dir = test_dir("refusal-followup");
                let path = dir.join("activity.json");
                let row = json!({"kind": "sent", "id": txid, "amount": "100", "fee": "1",
                    "nonce": "0", "time": now().to_string(), "status": refused, "raw": null});
                std::fs::write(&path, json!({"items": [row], "seen": null, "totals": {}}).to_string()).unwrap();
                std::fs::write(dir.join("settings.json"), r#"{"start_mining":false}"#).unwrap();
                let open = || {
                    let wallet = Backend::open(Config {
                        edition: Some(Edition::Mini), data: dir.clone(), net: net.into(), test_params: vec![],
                        genesis_time: Some(genesis), peers: vec![], pool_url: Some(url.clone()), allow_private_peers: true,
                    }).unwrap();
                    assert!(!wallet.take_keys(Arc::clone(&keys), Zeroizing::new(String::new()), false));
                    wallet
                };
                let status = |wallet: &Backend| {
                    let activity = wallet.call("wallet.activity", &json!({}));
                    activity["items"].as_array().unwrap().iter().find(|row| row["id"] == txid)
                        .unwrap()["status"].clone()
                };
                let mut wallet = open();
                wallet.tick_once();
                *lock(&state) = (mined, 0, mined, Reply::Mined);
                wallet.tick_once();
                assert_eq!(status(&wallet), refused, "{case}: account is still behind");
                assert_eq!(lookups.load(Ordering::SeqCst), 2, "{case}");

                if reopen {
                    wallet.stop_engines();
                    drop(wallet);
                    if legacy {
                        let mut saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                        saved["items"][0]["refusal_check"] = json!({"until": "320", "position": "1", "retry": true});
                        std::fs::write(&path, saved.to_string()).unwrap();
                    }
                    wallet = open();
                }
                for &fault in faults {
                    *lock(&state) = (followup, 1, mined, fault);
                    wallet.tick_once();
                    assert_eq!(status(&wallet), refused, "{case}: lookup failed");
                }
                *lock(&state) = (followup, 1, mined, if unknown { Reply::Unknown } else { Reply::Mined });
                wallet.tick_once();
                let expected = if unknown { refused.to_owned() } else { format!("in block {mined}") };
                let expected_lookups = 3 + faults.len();
                let actual = status(&wallet);
                let count = lookups.load(Ordering::SeqCst);
                println!("{case}: healthy follow-up {actual}, {count} lookups");
                if actual != expected || count != expected_lookups {
                    failures.push(format!("{case}: expected {expected} and {expected_lookups} lookups, got {actual} and {count}"));
                }
                wallet.stop_engines();
                drop(wallet);
                *lock(&state) = (481, 1, mined, Reply::Mined);
                let wallet = open();
                wallet.tick_once();
                let actual = status(&wallet);
                let count = lookups.load(Ordering::SeqCst);
                println!("{case}: reopened at 481 {actual}, {count} lookups");
                if actual != expected || count != expected_lookups {
                    failures.push(format!("{case}: after reopen expected {expected} and {expected_lookups} lookups, got {actual} and {count}"));
                }
                assert_eq!(posts.load(Ordering::SeqCst), 0, "{case}: no payment POSTs");
                wallet.stop_engines();
                drop(wallet);
                std::fs::remove_dir_all(dir).unwrap();
            }
            assert!(failures.is_empty(), "{}", failures.join("\n"));
        });
    }

    #[test]
    fn desktop_rc_faucet_order_recovery_distinguishes_upgrade_history() {
        let net = "goosecoin-3-test";
        let genesis = now() as i128 - 120;
        let params = goose_wallet::params_for(net, &[], Some(genesis)).unwrap();
        let recipient = [71; 32];
        let payee = addr::encode(&recipient);
        let pinned = payee.clone();
        with_receipt_server(move |_, target| {
            assert!(target.starts_with("/api/status?address="), "{target}");
            Some(("Set-Cookie: gf_id=upgrade123456789.0123456789abcdef01234567; Path=/; Max-Age=86400\r\n",
             json!({"ok": true, "mode": "live", "donation": {"address": pinned, "is_demo_placeholder": false},
                    "rocket": {"available": true, "cost_atomic": 1_000_000, "pending_invoice": null}})))
        }, |url| {
            let sender = Arc::new(Keys::generate(None).unwrap());
            let other = Arc::new(Keys::generate(None).unwrap());
            let sender_hex = goose_rules::codec::to_hex(&sender.addr);
            let chain = goose_rules::codec::to_hex(&params.chain_id());
            let amount = 1_000_050u64;
            let fee = 1_000;
            let (txid, raw) = send::build_send(&params, &sender, recipient, amount, fee, 0).unwrap();
            let txid = goose_rules::codec::to_hex(&txid);
            let raw = goose_rules::codec::to_hex(&raw);
            let invoice = "inv_upgrade_001";
            let created = now().saturating_sub(60);
            let session_path = |dir: &std::path::Path, wallet: &str| {
                let key = format!("v1|{net}|{chain}|{url}|{payee}|{wallet}");
                let hash = goose_rules::codec::to_hex(&goose_update::sha256(key.as_bytes()));
                dir.join(format!("faucet-session-{}.json", &hash[..24]))
            };
            let mut failures = Vec::new();
            for (case, mined, provenance, same_wallet, legacy_session, pending) in [
                ("old confirmed with session", true, "legacy", true, true, false),
                ("old confirmed without session", true, "legacy", true, false, false),
                ("old confirmed with another wallet", true, "legacy", false, true, false),
                ("old payment still on its way", false, "legacy", true, false, false),
                ("new payment on its way", false, "intent", true, false, true),
                ("new payment already in a block", true, "intent", true, false, true),
                ("new payment without an intent", true, "offer tip", true, false, true),
                ("new payment after pruning signed bytes", true, "sender", true, false, true),
                ("new payment with another wallet", true, "intent", false, false, false),
            ] {
                let dir = test_dir("faucet-upgrade");
                let keys = if same_wallet { &sender } else { &other };
                let address = keys.address();
                let session = session_path(&dir, &address);
                let status = if mined { "in block 123" } else { "on its way" };
                let mut record = json!({"kind": "sent", "id": txid, "amount": amount.to_string(), "fee": fee.to_string(),
                    "other": payee, "nonce": "0", "height": mined.then_some("123"), "time": created.to_string(),
                    "status": status, "raw": (!mined || provenance == "offer tip").then_some(&raw),
                    "faucet_invoice": invoice, "faucet_invoice_expires_at": (created + 300).to_string()});
                match provenance {
                    "intent" => record["send_intents"] = json!([format!("{}{}", sender_hex, "12".repeat(16))]),
                    "offer tip" => record["offer_tip"] = json!("120"),
                    "sender" => record["faucet_sender"] = json!(sender_hex),
                    _ => {}
                }
                std::fs::write(dir.join("activity.json"),
                    json!({"items": [record], "seen": null, "totals": {}}).to_string()).unwrap();
                if legacy_session {
                    let original_address = sender.address();
                    std::fs::write(session_path(&dir, &original_address), json!({"version": 1, "origin": url, "pinned_address": payee,
                        "wallet_address": original_address, "paid_invoices": [{"invoice_id": invoice, "txid": txid,
                        "amount_base": amount, "created_at": created}]}).to_string()).unwrap();
                }
                for opening in 1..=2 {
                    let wallet = Backend::open_with_faucet(Config {
                        edition: Some(Edition::Mini), data: dir.clone(), net: net.into(),
                        test_params: vec![], genesis_time: Some(genesis), peers: vec![],
                        pool_url: Some(url.clone()), allow_private_peers: true,
                    }, true, Some(crate::faucet::DevOverride {
                        origin: url.clone(), address: payee.clone(), rocket_unit_base: None,
                    })).unwrap();
                    assert!(!wallet.take_keys(Arc::clone(keys), Zeroizing::new(String::new()), false));
                    let activity = wallet.call("wallet.activity", &json!({}));
                    assert!(activity["items"].as_array().unwrap().iter()
                        .any(|row| row["id"] == txid && row["status"] == status), "{case}: {activity}");
                    let faucet = wallet.call("faucet.status", &json!({}));
                    assert_eq!(faucet["ok"], true, "{case}: {faucet}");
                    let order = &faucet["rocket"]["pending_invoice"];
                    println!("{case}, open {opening}: Activity {status}, pending {}", !order.is_null());
                    if order.is_object() != pending {
                        failures.push(format!("{case}, open {opening}: expected pending {pending}, got {order}"));
                    }
                    if pending {
                        assert_eq!(order["confirmation_unavailable"], true, "{case}: {order}");
                        assert_eq!(order["paid_txid"], txid, "{case}: {order}");
                    }
                    assert!(session.is_file(), "{case}: the faucet saved its session");
                    wallet.stop_engines();
                }
                std::fs::remove_dir_all(dir).unwrap();
            }
            assert!(failures.is_empty(), "{}", failures.join("\n"));
        });
    }

    #[test]
    fn confirm_reuses_its_activity_record() {
        check_confirmation_receipt(
            "confirmation-record",
            json!({"ok": false, "status": "rejected", "code": "E_TX_FUNDS"}),
            "refused (E_TX_FUNDS)",
        );
    }

    #[test]
    fn confirmation_tracks_its_activity_record() {
        check_confirmation_receipt("confirmation-status", json!({"ok": false, "error": "busy"}), "on its way");
    }

    #[test]
    fn confirmation_tracks_a_pool_result() {
        check_confirmation_receipt(
            "confirmation-pool-result",
            json!({"ok": true, "status": "rejected", "code": "busy"}),
            "on its way",
        );
    }

    #[test]
    fn confirmation_tracks_a_transaction_result() {
        check_confirmation_receipt(
            "confirmation-transaction-result",
            json!({"ok": true, "status": "rejected", "code": "E_TX_BUSY"}),
            "on its way",
        );
    }

    #[test]
    fn confirmation_uses_the_offer_status() {
        check_confirmation_receipt(
            "confirmation-offer",
            json!({"ok": true, "status": "rejected", "code": "E_TX_FUNDS"}),
            "refused (E_TX_FUNDS)",
        );
    }

    fn check_confirmation_receipt(name: &str, first_reply: Value, initial_status: &str) {
        #[derive(Default)]
        struct NodeState {
            posts: usize,
            mined_id: Option<String>,
            mined_lookups: usize,
            stopped: bool,
        }

        let dir = test_dir(name);
        std::fs::write(dir.join("settings.json"), r#"{"start_mining":false}"#).unwrap();
        let genesis = now() as i128 - 120;
        let net = "goosecoin-3-test";
        let params = goose_wallet::params_for(net, &[], Some(genesis)).unwrap();
        let chain = goose_rules::codec::to_hex(&params.chain_id());
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let pool_url = Some(format!("http://{}", server.local_addr().unwrap()));
        server.set_nonblocking(true).unwrap();
        let state = Arc::new(Mutex::new(NodeState::default()));
        let remote = Arc::clone(&state);
        let node = std::thread::spawn(move || loop {
            if lock(&remote).stopped {
                break;
            }
            let Ok((mut stream, _)) = server.accept() else {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            let Some((method, target, _)) = read_http(&stream) else { continue };
            let mut state = lock(&remote);
            let landed = state.mined_id.is_some();
            let body = if target == "/api/tx" && method == "POST" {
                state.posts += 1;
                if state.posts == 1 {
                    first_reply.clone()
                } else {
                    json!({"ok": true, "status": "accepted"})
                }
            } else if target.starts_with("/api/status") {
                json!({"ok": true, "chain_id": chain, "height": if landed { "201" } else { "200" }, "time": now().to_string()})
            } else if target.starts_with("/api/account") {
                json!({"ok": true, "balance": "500000000", "nonce": u64::from(landed).to_string()})
            } else if target.starts_with("/api/quote") {
                json!({"ok": true, "enough": true})
            } else if target.strip_prefix("/api/tx?id=").is_some_and(|id| state.mined_id.as_deref() == Some(id)) {
                state.mined_lookups += 1;
                json!({"ok": true, "status": "mined", "height": "201", "confirmations": "1"})
            } else {
                json!({"ok": false, "code": "not_found"})
            }
            .to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        });
        let wallet = Backend::open(Config {
            edition: Some(Edition::Mini), data: dir.clone(), net: net.into(), test_params: vec![],
            genesis_time: Some(genesis), peers: vec![], pool_url, allow_private_peers: true,
        }).unwrap();
        wallet.set_science_port(9);
        assert_eq!(wallet.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], true);
        wallet.tick();

        let mut confirm = json!({"to": addr::encode(&[88; 32]), "amount": "0.1"});
        confirm["intent_id"] = wallet.call("wallet.quote", &confirm)["intent_id"].clone();
        let activity = || wallet.call("wallet.activity", &json!({}));
        wallet.call("wallet.send", &confirm);
        let first = activity();
        let original = &first["items"][0];
        let id = original["id"].as_str().unwrap();
        lock(&state).mined_id = Some(id.to_string());
        wallet.tick();
        let after = activity();
        let repeat = wallet.call("wallet.send", &confirm);
        let sent = activity()["items"].as_array().unwrap().iter().filter(|x| x["kind"] == "sent").count();
        let (posts, mined_lookups) = {
            let mut state = lock(&state);
            state.stopped = true;
            (state.posts, state.mined_lookups)
        };
        node.join().unwrap();
        super::lock_tests::done(&wallet, &dir);

        assert!(mined_lookups > 0, "the original payment was looked up after the node advanced");
        assert_eq!(original["status"], initial_status);
        assert_eq!(after["items"][0]["status"], "in block 201");
        assert_eq!(posts, 1, "one payment was posted");
        assert_eq!(sent, 1, "one payment was recorded");
        assert_eq!(repeat["id"], id);
        assert_eq!(repeat["status"], "in block 201");
    }

    #[test]
    fn activity_lookup_covers_the_receipt_list() {
        #[derive(Default)]
        struct NodeState {
            tip: u64,
            requests: usize,
            looked_up: std::collections::HashSet<String>,
            posts: usize,
            stopped: bool,
        }

        let dir = test_dir("activity-lookup");
        std::fs::write(dir.join("settings.json"), r#"{"start_mining":false}"#).unwrap();
        let genesis = now() as i128 - 120;
        let net = "goosecoin-3-test";
        let params = goose_wallet::params_for(net, &[], Some(genesis)).unwrap();
        let chain = goose_rules::codec::to_hex(&params.chain_id());
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let pool_url = Some(format!("http://{}", server.local_addr().unwrap()));
        server.set_nonblocking(true).unwrap();
        let ids: std::collections::HashSet<_> = (0..17).map(|i| format!("{i:064x}")).collect();
        let oldest = format!("{:064x}", 0);
        let mined_id = oldest.clone();
        let state = Arc::new(Mutex::new(NodeState::default()));
        let remote = Arc::clone(&state);
        let node = std::thread::spawn(move || loop {
            if lock(&remote).stopped {
                break;
            }
            let Ok((mut stream, _)) = server.accept() else {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            let Some((method, target, _)) = read_http(&stream) else { continue };
            let mut state = lock(&remote);
            let body = if target == "/api/tx" && method == "POST" {
                state.posts += 1;
                json!({"ok": true, "status": "accepted"})
            } else if target.starts_with("/api/status") {
                json!({"ok": true, "chain_id": chain, "height": state.tip.to_string(), "time": now().to_string()})
            } else if target.starts_with("/api/account") {
                json!({"ok": true, "balance": "500000000", "nonce": "1"})
            } else if let Some(id) = target.strip_prefix("/api/tx?id=") {
                state.requests += 1;
                state.looked_up.insert(id.to_string());
                if id == mined_id {
                    json!({"ok": true, "status": "mined", "height": "201", "confirmations": "1"})
                } else {
                    json!({"ok": true, "status": "unknown"})
                }
            } else {
                json!({"ok": false, "code": "not_found"})
            }
            .to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        });
        let wallet = Backend::open(Config {
            edition: Some(Edition::Mini), data: dir.clone(), net: net.into(), test_params: vec![],
            genesis_time: Some(genesis), peers: vec![], pool_url, allow_private_peers: true,
        }).unwrap();
        wallet.set_science_port(9);
        assert_eq!(wallet.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], true);

        let first_time = now().saturating_sub(1000);
        let rows: Vec<_> = (0..17).map(|i| json!({
            "kind": "sent", "id": format!("{i:064x}"), "amount": "100", "fee": "1", "nonce": "0",
            "time": (first_time + i).to_string(),
            "status": if i == 0 { "refused (E_TX_FUNDS)" } else { "refused (busy)" },
        })).collect();
        std::fs::write(dir.join("activity.json"), json!({"items": rows}).to_string()).unwrap();
        lock(&wallet.inner).activity = crate::store::Activity::load(&dir);

        let mut most_per_tip = 0;
        for tip in 201..=322 {
            let before = {
                let mut state = lock(&state);
                state.tip = tip;
                state.requests
            };
            wallet.tick();
            let state = lock(&state);
            most_per_tip = most_per_tip.max(state.requests - before);
            if state.looked_up == ids {
                break;
            }
        }
        let activity = wallet.call("wallet.activity", &json!({}));
        let items = activity["items"].as_array().unwrap();
        let original = items.iter().find(|row| row["id"] == oldest).unwrap();
        let (looked_up, posts) = {
            let mut state = lock(&state);
            state.stopped = true;
            (std::mem::take(&mut state.looked_up), state.posts)
        };
        node.join().unwrap();
        super::lock_tests::done(&wallet, &dir);

        assert_eq!(items.len(), 17);
        assert_eq!(looked_up.len(), ids.len(), "each receipt was looked up within its window");
        assert_eq!(looked_up, ids);
        assert_eq!(original["status"], "in block 201");
        assert!(most_per_tip <= 16, "lookups per tip: {most_per_tip}");
        assert_eq!(posts, 0);
    }

    #[test]
    fn activity_lookup_across_sessions() {
        use std::collections::HashSet;

        #[derive(Default)]
        struct NodeState {
            tip: u64,
            lookups: Vec<String>,
            posts: usize,
            stopped: bool,
        }

        let mut failures = Vec::new();
        for (count, mined) in [(1usize, false), (16, false), (17, false), (40, false), (17, true)] {
            let dir = test_dir("activity-sessions");
            std::fs::write(dir.join("settings.json"), r#"{"start_mining":false}"#).unwrap();
            let net = "goosecoin-3-test";
            let genesis = now() as i128 - 120;
            let params = goose_wallet::params_for(net, &[], Some(genesis)).unwrap();
            let chain = goose_rules::codec::to_hex(&params.chain_id());
            let server = TcpListener::bind("127.0.0.1:0").unwrap();
            let pool_url = format!("http://{}", server.local_addr().unwrap());
            server.set_nonblocking(true).unwrap();
            let id = |i| format!("{i:064x}");
            let newest = id(count - 1);
            let mined_id = mined.then(|| newest.clone());
            let state = Arc::new(Mutex::new(NodeState::default()));
            let remote = Arc::clone(&state);
            let node = std::thread::spawn(move || loop {
                if lock(&remote).stopped {
                    break;
                }
                let Ok((mut stream, _)) = server.accept() else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                let Some((method, target, _)) = read_http(&stream) else { continue };
                let mut state = lock(&remote);
                let body = if target.starts_with("/api/status") {
                    json!({"ok": true, "chain_id": chain, "height": state.tip.to_string(), "time": now().to_string()})
                } else if target.starts_with("/api/account") {
                    json!({"ok": true, "balance": "500000000", "nonce": "1"})
                } else if let Some(id) = target.strip_prefix("/api/tx?id=") {
                    state.lookups.push(id.to_owned());
                    if mined_id.as_deref() == Some(id) {
                        json!({"ok": true, "status": "mined", "height": "201", "confirmations": (state.tip - 200).to_string()})
                    } else {
                        json!({"ok": true, "status": "unknown"})
                    }
                } else {
                    state.posts += usize::from(method == "POST" && target == "/api/tx");
                    json!({"ok": false, "code": "not_found"})
                }
                .to_string();
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
            let open = || {
                let wallet = Backend::open(Config {
                    edition: Some(Edition::Mini), data: dir.clone(), net: net.into(), test_params: vec![],
                    genesis_time: Some(genesis), peers: vec![], pool_url: Some(pool_url.clone()), allow_private_peers: true,
                }).unwrap();
                wallet.set_science_port(9);
                wallet
            };
            let wallet = open();
            assert_eq!(wallet.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], true);
            wallet.stop_engines();
            drop(wallet);

            let first_time = now().saturating_sub(1000);
            let record = |i: usize| json!({
                "kind": "sent", "id": id(i), "amount": "100", "fee": "1", "nonce": "0",
                "time": (first_time + i as u64).to_string(),
                "status": if mined && i == count - 1 { "refused (E_TX_FUNDS)" } else { "refused (E_TX_NONCE)" },
            });
            let path = dir.join("activity.json");
            std::fs::write(&path, json!({"items": (0..count).map(record).collect::<Vec<_>>()} ).to_string()).unwrap();
            let first_bound = count.div_ceil(16);
            let added = 3;
            let expanded_bound = (count + added).div_ceil(16);
            let insertion = first_bound + 1;
            let tips = if mined { 121 } else { insertion + expanded_bound + 1 };
            let mut batches = Vec::with_capacity(tips);
            let mut final_receipt = Value::Null;
            for step in 0..tips {
                if !mined && step == insertion {
                    let mut activity: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                    activity["items"].as_array_mut().unwrap().extend((count..count + added).map(record));
                    std::fs::write(&path, activity.to_string()).unwrap();
                }
                lock(&state).tip = 201 + step as u64;
                let wallet = open();
                assert_eq!(wallet.call("wallet.unlock", &json!({}))["ok"], true);
                wallet.tick();
                batches.push(std::mem::take(&mut lock(&state).lookups));
                if mined && step + 1 == tips {
                    let activity = wallet.call("wallet.activity", &json!({}));
                    final_receipt = activity["items"].as_array().unwrap().iter()
                        .find(|row| row["id"] == newest).unwrap()["status"].clone();
                }
                wallet.stop_engines();
            }
            let posts = {
                let mut state = lock(&state);
                state.stopped = true;
                state.posts
            };
            node.join().unwrap();
            std::fs::remove_dir_all(&dir).unwrap();

            let largest = batches.iter().map(Vec::len).max().unwrap_or_default();
            if largest > 16 || posts != 0 {
                failures.push(format!("N={count}: maximum lookups per tip {largest}, payment posts {posts}"));
            }
            if mined {
                let first = batches.iter().position(|batch| batch.contains(&newest)).map(|step| 201 + step);
                println!("121 sessions: newest record first lookup at {first:?}, final status {final_receipt}");
                if !batches[..first_bound].iter().any(|batch| batch.contains(&newest)) || final_receipt != "in block 201" {
                    failures.push(format!("N=17 newest record: lookup at {first:?}, final status {final_receipt}"));
                }
            } else {
                for (start, end, total, bound) in [
                    (0, insertion, count, first_bound),
                    (insertion, tips, count + added, expanded_bound),
                    (insertion.saturating_sub(expanded_bound - 1), tips, count, expanded_bound),
                ] {
                    let expected: HashSet<_> = (0..total).map(id).collect();
                    for (index, window) in batches[start..end].windows(bound).enumerate() {
                        let seen: HashSet<_> = window.iter().flatten().cloned().collect();
                        let missing = expected.difference(&seen).count();
                        if missing != 0 {
                            failures.push(format!("N={total}: {missing} records missed in {bound} tips starting at {}", 201 + start + index));
                        }
                    }
                }
                println!("N={count} then {}: {tips} sessions, maximum {largest} lookups per tip", count + added);
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn activity_receipt_lifecycle() {
        use std::path::Path;
        use std::sync::mpsc::{Receiver, Sender, channel};

        #[derive(Clone, Copy)]
        enum Offer {
            Accepted,
            Known,
            Incomplete,
            Malformed,
            Refused(&'static str),
            Unavailable,
            Disconnected,
        }

        enum Lookup {
            Unknown,
            Waiting,
            Mined { id: String, echoed: String },
        }

        struct Script {
            dir: PathBuf,
            tip: u64,
            nonce: u64,
            offer: Offer,
            lookup: Lookup,
            posts: Vec<(String, String)>,
            asked: Vec<String>,
            hold_post: Option<(Sender<()>, Receiver<()>)>,
            stopped: bool,
        }

        impl Script {
            fn new(dir: &Path, offer: Offer) -> Self {
                Self {
                    dir: dir.to_owned(), tip: 200, nonce: 0, offer, lookup: Lookup::Unknown,
                    posts: vec![], asked: vec![], hold_post: None, stopped: false,
                }
            }
        }

        let net = "goosecoin-3-test";
        let genesis = now() as i128 - 120;
        let params = goose_wallet::params_for(net, &[], Some(genesis)).unwrap();
        let chain = goose_rules::codec::to_hex(&params.chain_id());
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let pool = format!("http://{}", server.local_addr().unwrap());
        server.set_nonblocking(true).unwrap();
        let state = Arc::new(Mutex::new(Script::new(Path::new(""), Offer::Accepted)));
        let remote = Arc::clone(&state);
        let node = std::thread::spawn(move || loop {
            if lock(&remote).stopped {
                break;
            }
            let Ok((mut stream, _)) = server.accept() else {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            let Some((method, target, request)) = read_http(&stream) else { continue };
            let mut script = lock(&remote);
            let mut http = 200;
            let is_post = target == "/api/tx" && method == "POST";
            let response = if is_post {
                let request: Value = serde_json::from_slice(&request).unwrap();
                let bytes = request["tx"].as_str().unwrap();
                let saved: Value = serde_json::from_slice(&std::fs::read(script.dir.join("activity.json")).unwrap()).unwrap();
                let id = saved["items"].as_array().unwrap().iter()
                    .find(|row| row["raw"] == bytes && row["status"] == "on its way")
                    .and_then(|row| row["id"].as_str()).unwrap_or_default();
                script.posts.push((id.to_owned(), bytes.to_owned()));
                match script.offer {
                    Offer::Accepted => json!({"ok": true, "status": "accepted"}),
                    Offer::Known => json!({"ok": true, "status": "known"}),
                    Offer::Incomplete => json!({"ok": true}),
                    Offer::Malformed => Value::Null,
                    Offer::Refused(code) => json!({"ok": false, "status": "rejected", "code": code}),
                    Offer::Unavailable => {
                        http = 503;
                        json!({"ok": false, "error": "busy"})
                    }
                    Offer::Disconnected => continue,
                }
            } else if target.starts_with("/api/status") {
                json!({"ok": true, "chain_id": chain, "height": script.tip.to_string(), "time": now().to_string()})
            } else if target.starts_with("/api/account") {
                json!({"ok": true, "balance": "500000000", "nonce": script.nonce.to_string()})
            } else if target.starts_with("/api/quote") {
                json!({"ok": true, "enough": true})
            } else if let Some(wanted) = target.strip_prefix("/api/tx?id=") {
                script.asked.push(wanted.to_owned());
                match &script.lookup {
                    Lookup::Mined { id, echoed } if id == wanted =>
                        json!({"ok": true, "id": echoed, "status": "mined", "height": "201", "confirmations": (script.tip - 200).to_string()}),
                    Lookup::Waiting => json!({"ok": true, "id": wanted, "status": "waiting"}),
                    _ => json!({"ok": true, "id": wanted, "status": "unknown"}),
                }
            } else {
                http = 404;
                json!({"ok": false, "error": "not_found"})
            };
            let body = if response.is_null() { "{".into() } else { response.to_string() };
            let hold = if is_post { script.hold_post.take() } else { None };
            drop(script);
            let mut reply = move || {
                let _ = write!(stream, "HTTP/1.1 {http} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            };
            if let Some((posted, resume)) = hold {
                std::thread::spawn(move || {
                    if posted.send(()).is_ok() && resume.recv_timeout(Duration::from_secs(5)).is_ok() {
                        reply();
                    }
                });
            } else {
                reply();
            }
        });

        let open = |dir: &Path| {
            let wallet = Backend::open(Config {
                edition: Some(Edition::Mini), data: dir.to_owned(), net: net.into(), test_params: vec![],
                genesis_time: Some(genesis), peers: vec![], pool_url: Some(pool.clone()), allow_private_peers: true,
            }).unwrap();
            wallet.set_science_port(9);
            wallet
        };
        let make = |dir: &Path| {
            std::fs::write(dir.join("settings.json"), r#"{"start_mining":false}"#).unwrap();
            let wallet = open(dir);
            assert_eq!(wallet.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], true);
            wallet
        };
        let reopen = |wallet: Arc<Backend>, dir: &Path| {
            wallet.stop_engines();
            drop(wallet);
            let wallet = open(dir);
            assert_eq!(wallet.call("wallet.unlock", &json!({}))["ok"], true);
            wallet
        };
        let review = |wallet: &Backend| {
            let mut draft = json!({"to": addr::encode(&[88; 32]), "amount": "0.1"});
            let quote = wallet.call("wallet.quote", &draft);
            assert_eq!(quote["ok"], true);
            assert_eq!(quote["enough"], true);
            draft["fee"] = quote["fee_goose"].clone();
            draft["intent_id"] = quote["intent_id"].clone();
            draft
        };
        let receipt = |wallet: &Backend, id: &str| {
            wallet.call("wallet.activity", &json!({}))["items"].as_array().unwrap().iter()
                .find(|row| row["id"] == id).map(|row| row["status"].as_str().unwrap().to_owned()).unwrap_or_default()
        };
        let look = |wallet: &Backend, tip, nonce, lookup| {
            {
                let mut script = lock(&state);
                script.tip = tip;
                script.nonce = nonce;
                script.lookup = lookup;
                script.asked.clear();
            }
            wallet.tick();
            std::mem::take(&mut lock(&state).asked)
        };
        let matched = |id: &str| Lookup::Mined { id: id.into(), echoed: id.into() };
        let mut failures = Vec::new();
        let mut check = |case: &str, stage: &str, passes: bool| {
            if !passes {
                failures.push(format!("{case}: {stage}"));
            }
        };

        for (case, offer, expected, warning) in [
            ("accepted", Offer::Accepted, "on its way", ""),
            ("known", Offer::Known, "on its way", ""),
            ("incomplete", Offer::Incomplete, "on its way", "The node did not answer"),
            ("malformed", Offer::Malformed, "on its way", "The node did not answer"),
            ("unknown refusal", Offer::Refused("E_TX_BUSY"), "on its way", "The node did not answer"),
            ("soft refusal", Offer::Refused("E_TX_FUNDS"), "refused (E_TX_FUNDS)", "did not take this send"),
            ("first nonce refusal", Offer::Refused("E_TX_NONCE"), "refused (E_TX_NONCE)", "did not take this send"),
            ("amount refusal", Offer::Refused("E_TX_AMOUNT"), "refused (E_TX_AMOUNT)", "did not take this send"),
            ("fee refusal", Offer::Refused("E_TX_FEE"), "refused (E_TX_FEE)", "did not take this send"),
            ("address refusal", Offer::Refused("E_TX_ADDR"), "refused (E_TX_ADDR)", "did not take this send"),
            ("key refusal", Offer::Refused("E_TX_KEY"), "refused (E_TX_KEY)", "did not take this send"),
            ("signature refusal", Offer::Refused("E_TX_SIG"), "refused (E_TX_SIG)", "did not take this send"),
            ("503", Offer::Unavailable, "on its way", "The node did not answer"),
            ("disconnected", Offer::Disconnected, "on its way", "The node did not answer"),
        ] {
            let dir = test_dir("activity-lifecycle");
            *lock(&state) = Script::new(&dir, offer);
            let mut wallet = make(&dir);
            let confirm = review(&wallet);
            {
                let script = lock(&state);
                check(case, "the quote made no POST or lookup", script.posts.is_empty() && script.asked.is_empty());
            }
            let first = wallet.call("wallet.send", &confirm);
            let id = first["id"].as_str().unwrap_or_default();
            let warnings = first["warnings"].as_array();
            let correct_warning = if warning.is_empty() {
                warnings.is_some_and(Vec::is_empty)
            } else {
                warnings.is_some_and(|w| w.len() == 1 && w[0].as_str().is_some_and(|text| text.contains(warning)))
            };
            check(case, "the first reply set the receipt status and warning", first["ok"] == true &&
                first["status"] == expected && receipt(&wallet, id) == expected && correct_warning);
            {
                let script = lock(&state);
                check(case, "the one POST used the saved pending record", script.posts.len() == 1 &&
                    script.posts[0].0 == id && !id.is_empty() && script.asked.is_empty());
            }
            if case == "accepted" {
                check(case, "wallet lock succeeded", wallet.call("wallet.lock", &json!({}))["ok"] == true);
                check(case, "the locked wallet gated confirmation and lookup",
                    wallet.call("wallet.send", &confirm)["ok"] == false && look(&wallet, 200, 0, Lookup::Unknown).is_empty());
                wallet = reopen(wallet, &dir);
            }
            let same = wallet.call("wallet.send", &confirm);
            {
                let script = lock(&state);
                check(case, "the same intent reused its record without I/O", same["id"] == id &&
                    same["status"] == expected && script.posts.len() == 1 && script.asked.is_empty());
            }
            let final_refusal = matches!(offer, Offer::Refused("E_TX_AMOUNT" | "E_TX_FEE" | "E_TX_ADDR" | "E_TX_KEY" | "E_TX_SIG"));
            let queries = if final_refusal { vec![] } else { vec![id.to_owned()] };
            check(case, "lookup without nonce consumption did not change the receipt",
                look(&wallet, 201, 0, matched(id)) == queries && receipt(&wallet, id) == expected);
            if case == "accepted" {
                let wrong = Lookup::Mined { id: id.into(), echoed: "ff".repeat(32) };
                check(case, "a mismatched lookup reply did not settle the receipt",
                    look(&wallet, 202, 1, wrong) == queries && receipt(&wallet, id) == expected);
            }
            let settled = if final_refusal { expected } else { "in block 201" };
            check(case, "the exact lookup at a consumed nonce settled only provisional receipts",
                look(&wallet, 203, 1, matched(id)) == queries && receipt(&wallet, id) == settled);
            let same = wallet.call("wallet.send", &confirm);
            {
                let script = lock(&state);
                check(case, "reusing a settled receipt made no new POST or lookup",
                    same["id"] == id && same["status"] == settled && script.posts.len() == 1 && script.asked.is_empty());
            }
            super::lock_tests::done(&wallet, &dir);
        }

        for (case, offer) in [
            ("accepted reply after lookup", Offer::Accepted),
            ("refusal reply after lookup", Offer::Refused("E_TX_FUNDS")),
            ("incomplete reply after lookup", Offer::Incomplete),
        ] {
            let dir = test_dir("activity-reply");
            let (posted, arrived) = channel();
            let (resume, held) = channel();
            {
                let mut script = lock(&state);
                *script = Script::new(&dir, offer);
                script.hold_post = Some((posted, held));
            }
            let wallet = make(&dir);
            let confirm = review(&wallet);
            let sender = Arc::clone(&wallet);
            let send = std::thread::spawn(move || sender.call("wallet.send", &confirm));
            arrived.recv_timeout(Duration::from_secs(5)).unwrap();
            let id = lock(&state).posts.first().unwrap().0.clone();
            check(case, "the in-flight POST already had a pending record",
                !id.is_empty() && receipt(&wallet, &id) == "on its way");
            check(case, "the exact lookup settled the record before the POST reply",
                look(&wallet, 201, 1, matched(&id)) == [id.as_str()] && receipt(&wallet, &id) == "in block 201");
            resume.send(()).unwrap();
            let response = send.join().unwrap();
            check(case, "the older reply preserved the paid receipt without extra I/O",
                response["status"] == "in block 201" && response["id"] == id &&
                response["warnings"].as_array().is_some_and(Vec::is_empty) &&
                receipt(&wallet, &id) == "in block 201" && lock(&state).posts.len() == 1);
            super::lock_tests::done(&wallet, &dir);
        }

        for (case, lookup, expected, toast) in [
            ("reoffer with absence", Lookup::Unknown, "refused (nonce_used_elsewhere)", Some("nonce_used_elsewhere")),
            ("reoffer with waiting send", Lookup::Waiting, "on its way", None),
        ] {
            let dir = test_dir("activity-reoffer");
            *lock(&state) = Script::new(&dir, Offer::Unavailable);
            let wallet = make(&dir);
            let confirm = review(&wallet);
            let first = wallet.call("wallet.send", &confirm);
            let id = first["id"].as_str().unwrap_or_default();
            check(case, "the unavailable reply left the payment pending", first["status"] == "on its way");
            lock(&state).offer = Offer::Refused("E_TX_NONCE");
            wallet.offer_sends_again_now();
            let asked = look(&wallet, 201, 1, lookup);
            {
                let script = lock(&state);
                check(case, "the reoffer used precisely the first POST's bytes and ID",
                    script.posts.len() == 2 && script.posts[0].0 == id && script.posts[0] == script.posts[1]);
            }
            check(case, "the nonce reply required a second exact lookup",
                asked == [id, id] && receipt(&wallet, id) == expected);
            let events = wallet.take_events();
            let refusals: Vec<_> = events.iter().filter(|(name, _)| name == "refused").map(|(_, event)| event).collect();
            check(case, "only the proven nonce outcome emitted a refusal", match toast {
                Some(code) => refusals.len() == 1 && refusals[0]["id"] == id && refusals[0]["code"] == code,
                None => refusals.is_empty(),
            });
            check(case, "the exact ID remained eligible for settlement",
                look(&wallet, 202, 1, matched(id)) == [id] && receipt(&wallet, id) == "in block 201");
            super::lock_tests::done(&wallet, &dir);
        }

        for (case, next_offer, expected) in [
            ("accepted reoffer", Offer::Accepted, "on its way"),
            ("unclear reoffer", Offer::Incomplete, "on its way"),
            ("unknown reoffer status", Offer::Refused("E_TX_BUSY"), "on its way"),
            ("provisional reoffer status", Offer::Refused("E_TX_FUNDS"), "refused (E_TX_FUNDS)"),
            ("final reoffer status", Offer::Refused("E_TX_FEE"), "refused (E_TX_FEE)"),
        ] {
            let dir = test_dir("activity-next-offer");
            *lock(&state) = Script::new(&dir, Offer::Incomplete);
            let wallet = make(&dir);
            let confirm = review(&wallet);
            let first = wallet.call("wallet.send", &confirm);
            let id = first["id"].as_str().unwrap_or_default();
            lock(&state).offer = next_offer;
            wallet.offer_sends_again_now();
            let asked = look(&wallet, 201, 0, Lookup::Unknown);
            let script = lock(&state);
            check(case, "the reoffer had the expected status and used the saved bytes",
                asked == [id] && receipt(&wallet, id) == expected && script.posts.len() == 2 &&
                script.posts[0].0 == id && script.posts[0] == script.posts[1]);
            drop(script);
            super::lock_tests::done(&wallet, &dir);
        }

        let dir = test_dir("activity-save");
        *lock(&state) = Script::new(&dir, Offer::Accepted);
        let wallet = make(&dir);
        let confirm = review(&wallet);
        std::fs::create_dir(dir.join("activity.json")).unwrap();
        let result = wallet.call("wallet.send", &confirm);
        check("save", "a failed Activity save left the intent unposted",
            result["ok"] == false && lock(&state).posts.is_empty() &&
            wallet.call("wallet.activity", &json!({}))["items"].as_array().is_some_and(Vec::is_empty));
        super::lock_tests::done(&wallet, &dir);

        let dir = test_dir("activity-reorg");
        *lock(&state) = Script::new(&dir, Offer::Accepted);
        let wallet = make(&dir);
        let confirm = review(&wallet);
        let first = wallet.call("wallet.send", &confirm);
        let id = first["id"].as_str().unwrap_or_default();
        check("reorg", "the original transaction was first paid",
            look(&wallet, 201, 1, matched(id)) == [id] && receipt(&wallet, id) == "in block 201");
        check("reorg", "the removed block returned the same record to pending",
            look(&wallet, 202, 0, Lookup::Unknown) == [id] && receipt(&wallet, id) == "on its way" &&
            wallet.call("wallet.send", &confirm)["id"] == id && lock(&state).posts.len() == 1);
        super::lock_tests::done(&wallet, &dir);

        let dir = test_dir("activity-deadline");
        *lock(&state) = Script::new(&dir, Offer::Incomplete);
        let wallet = make(&dir);
        let confirm = review(&wallet);
        let first = wallet.call("wallet.send", &confirm);
        let id = first["id"].as_str().unwrap_or_default();
        {
            let mut inner = lock(&wallet.inner);
            let item = inner.activity.items.iter_mut().find(|x| x.id.as_deref() == Some(id)).unwrap();
            item.faucet_invoice_expires_at = Some(now().saturating_sub(1));
            inner.activity.save(&dir).unwrap();
        }
        wallet.offer_sends_again_now();
        check("invoice deadline", "the expired invoice stopped offering the saved transaction",
            look(&wallet, 201, 0, Lookup::Unknown) == [id, id] && receipt(&wallet, id) == "refused (invoice_expired)" &&
            lock(&state).posts.len() == 1);
        check("invoice deadline", "its exact ID could still be paid",
            look(&wallet, 202, 1, matched(id)) == [id] && receipt(&wallet, id) == "in block 201");
        super::lock_tests::done(&wallet, &dir);

        let dir = test_dir("activity-intents");
        *lock(&state) = Script::new(&dir, Offer::Accepted);
        let wallet = make(&dir);
        let confirm = review(&wallet);
        let first = wallet.call("wallet.send", &confirm);
        let second_confirm = review(&wallet);
        let second = wallet.call("wallet.send", &second_confirm);
        {
            let script = lock(&state);
            check("new intent", "the same recipient and amount allowed a different intent and transaction",
                confirm["to"] == second_confirm["to"] && confirm["amount"] == second_confirm["amount"] &&
                confirm["intent_id"] != second_confirm["intent_id"] && first["id"] != second["id"] &&
                first["status"] == "on its way" && second["status"] == "on its way" &&
                script.posts.len() == 2 && script.posts[0].1 != script.posts[1].1 && script.asked.is_empty());
        }
        lock(&state).offer = Offer::Refused("E_TX_NONCE");
        let following = wallet.call("wallet.send", &review(&wallet));
        check("following intent", "a nonce reply behind earlier sends left the new payment pending",
            following["status"] == "on its way" && following["warnings"].as_array().is_some_and(|warnings|
                warnings.len() == 1 && warnings[0].as_str().is_some_and(|w| w.contains("earlier send has not reached"))));

        let other = test_dir("activity-other-wallet");
        std::fs::copy(dir.join("activity.json"), other.join("activity.json")).unwrap();
        {
            let mut script = lock(&state);
            script.dir = other.clone();
            script.offer = Offer::Accepted;
        }
        let other_wallet = make(&other);
        let old_quote = other_wallet.call("wallet.send", &confirm);
        let from_other = other_wallet.call("wallet.send", &review(&other_wallet));
        {
            let script = lock(&state);
            check("another wallet", "the same intent ID did not take over another sender's historical record",
                old_quote["ok"] == false && from_other["status"] == "on its way" && from_other["id"] != first["id"] &&
                receipt(&other_wallet, first["id"].as_str().unwrap_or_default()) == "on its way" &&
                script.posts.len() == 4 && script.posts[3].1 != script.posts[0].1 && script.asked.is_empty());
        }
        super::lock_tests::done(&other_wallet, &other);
        super::lock_tests::done(&wallet, &dir);

        let legacy = |i: usize, status: &str| json!({
            "kind": "sent", "id": format!("{i:064x}"), "amount": "100", "fee": "1", "nonce": "0",
            "time": (now().saturating_sub(1000) + i as u64).to_string(), "status": status,
        });
        let write_legacy = |dir: &Path, rows: Vec<Value>| {
            std::fs::write(dir.join("activity.json"), json!({"items": rows}).to_string()).unwrap();
        };
        let id_at = |i: usize| format!("{i:064x}");
        let dir = test_dir("activity-legacy");
        *lock(&state) = Script::new(&dir, Offer::Accepted);
        let statuses = ["on its way", "refused (E_TX_FUNDS)", "refused (E_TX_FEE)", "in block 200", "old status"];
        write_legacy(&dir, statuses.iter().enumerate().map(|(i, status)| legacy(i, status)).collect());
        let wallet = make(&dir);
        for (i, status) in statuses.iter().enumerate() {
            check("legacy", "the wallet kept the stored status on open", receipt(&wallet, &id_at(i)) == *status);
        }
        let pending = id_at(0);
        let refused = id_at(1);
        check("legacy", "the first tip checked pending and provisional receipts only",
            look(&wallet, 201, 1, matched(&pending)) == [pending.clone(), refused.clone()] &&
            receipt(&wallet, &pending) == "in block 201");
        check("legacy", "the provisional receipt was still eligible at its last tip",
            look(&wallet, 321, 1, Lookup::Unknown) == [refused.clone()] &&
            receipt(&wallet, &refused) == "refused (E_TX_FUNDS)");
        let wallet = reopen(wallet, &dir);
        check("legacy", "an expired receipt stayed closed to lookup after reopen",
            look(&wallet, 322, 1, matched(&refused)).is_empty() && receipt(&wallet, &refused) == "refused (E_TX_FUNDS)");
        check("legacy", "there were no POSTs for migrated records", lock(&state).posts.is_empty());
        super::lock_tests::done(&wallet, &dir);

        let dir = test_dir("activity-legacy-queue");
        *lock(&state) = Script::new(&dir, Offer::Accepted);
        write_legacy(&dir, (0..17).map(|i| legacy(i, "refused (E_TX_FUNDS)")).collect());
        let wallet = make(&dir);
        let last = id_at(16);
        let first = look(&wallet, 201, 1, Lookup::Unknown);
        let wallet = reopen(wallet, &dir);
        let second = look(&wallet, 202, 1, matched(&last));
        let covered: std::collections::HashSet<_> = first.iter().chain(&second).collect();
        check("legacy queue", "two capped tips with an intervening reopen covered all 17 exact IDs",
            first.len() == 16 && !first.contains(&last) && second.len() <= 16 && covered.len() == 17 &&
            (0..17).all(|i| covered.contains(&id_at(i))) && receipt(&wallet, &last) == "in block 201");
        check("legacy queue", "there were no POSTs", lock(&state).posts.is_empty());
        super::lock_tests::done(&wallet, &dir);

        lock(&state).stopped = true;
        node.join().unwrap();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn rocket_send_refuses_queue_behind_earlier_and_stops_rebroadcast_after_expiry() {
        let pinned = addr::encode(&[77u8; 32]);
        let other = addr::encode(&[88u8; 32]);
        let params = goose_wallet::params_for("goosecoin-3-test", &[], Some(1_800_000_000)).unwrap();
        let chain_id = goose_rules::codec::to_hex(&params.chain_id());

        // Mock node server with controllable nonce, post_tx mode, post counter, and tx lookup.
        let node_nonce = Arc::new(AtomicU64::new(0));
        let post_drop = Arc::new(AtomicBool::new(false));
        let post_count = Arc::new(AtomicUsize::new(0));
        let mined_txids: Arc<Mutex<std::collections::HashSet<String>>> =
            Arc::new(Mutex::new(std::collections::HashSet::new()));
        let waiting_txid: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let tx_lookup_missing = Arc::new(AtomicBool::new(false));
        let node_stop = Arc::new(AtomicBool::new(false));

        let nl = TcpListener::bind("127.0.0.1:0").unwrap();
        let node_url = format!("http://127.0.0.1:{}", nl.local_addr().unwrap().port());
        nl.set_nonblocking(true).unwrap();
        let (nn, pd, pc, mt, wt, tlm, ns, cid, node_params) = (
            node_nonce.clone(),
            post_drop.clone(),
            post_count.clone(),
            mined_txids.clone(),
            waiting_txid.clone(),
            tx_lookup_missing.clone(),
            node_stop.clone(),
            chain_id.clone(),
            params.clone(),
        );
        let node_srv = std::thread::spawn(move || {
            while !ns.load(Ordering::SeqCst) {
                let Ok((mut s, _)) = nl.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                let _ = s.set_nonblocking(false);
                let Some((method, target, req_body)) = read_http(&s) else { continue };
                if method == "POST" && target == "/api/tx" {
                    pc.fetch_add(1, Ordering::SeqCst);
                    if pd.load(Ordering::SeqCst) {
                        drop(s);
                        continue;
                    }
                    let expected_nonce = nn.load(Ordering::SeqCst);
                    let tx_nonce = serde_json::from_slice::<Value>(&req_body)
                        .ok()
                        .and_then(|v| v["tx"].as_str().map(str::to_string))
                        .and_then(|hex| goose_rules::codec::from_hex(&hex).ok())
                        .and_then(|raw| goose_rules::offer::decode_tx(&node_params, 200, &raw).ok())
                        .and_then(|tx| match tx {
                            goose_rules::codec::Tx::Send(s) => Some(s.nonce),
                            _ => None,
                        });
                    let body = if tx_nonce.is_some_and(|n| n != expected_nonce) {
                        json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"})
                    } else {
                        json!({"ok": true, "status": "accepted"})
                    }
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes());
                    continue;
                }
                let missing = target.starts_with("/api/tx?id=") && tlm.load(Ordering::SeqCst);
                let (status, body) = if missing {
                    ("404 Not Found", json!({"ok": false, "error": "not_found"}))
                } else {
                    ("200 OK", if target.starts_with("/api/status") {
                    json!({"ok": true, "ready": true, "net_id": "goosecoin-3-test", "chain_id": cid, "height": "200", "time": now().to_string()})
                } else if target.starts_with("/api/account") {
                    json!({"ok": true, "balance": "500000000", "nonce": nn.load(Ordering::SeqCst).to_string(), "height": "200"})
                } else if target.starts_with("/api/quote") {
                    json!({"ok": true, "enough": true, "fee": "1000000"})
                } else if target.starts_with("/api/tx?id=") {
                    let qid = target.trim_start_matches("/api/tx?id=");
                    let mined = mt.lock().unwrap().contains(qid);
                    let waiting = wt.lock().unwrap().as_deref() == Some(qid);
                    if mined {
                        json!({"ok": true, "status": "mined", "height": "200", "confirmations": "1"})
                    } else if waiting {
                        json!({"ok": true, "status": "waiting"})
                    } else {
                        json!({"ok": true, "status": "unknown"})
                    }
                } else {
                    json!({"ok": false, "code": "not_found"})
                    })
                };
                let body = body.to_string();
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        // Mock live faucet server issuing one rocket invoice + accepting cancel.
        let fl = TcpListener::bind("127.0.0.1:0").unwrap();
        let faucet_url = format!("http://127.0.0.1:{}", fl.local_addr().unwrap().port());
        fl.set_nonblocking(true).unwrap();
        let faucet_stop = Arc::new(AtomicBool::new(false));
        let (fs, pin_bg) = (faucet_stop.clone(), pinned.clone());
        let inv_seq = Arc::new(AtomicUsize::new(0));
        let inv_bg = inv_seq.clone();
        let faucet_srv = std::thread::spawn(move || {
            while !fs.load(Ordering::SeqCst) {
                let Ok((mut s, _)) = fl.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                let _ = s.set_nonblocking(false);
                let Some((_method, target, request_body)) = read_http(&s) else { continue };
                let (extra_hdr, body) = if target.starts_with("/api/status") {
                    (
                        "Set-Cookie: gf_id=abcdefghij.0123456789abcdef01234567; Path=/; HttpOnly; Max-Age=86400\r\n",
                        json!({
                            "ok": true,
                            "mode": "live",
                            "donation": {"available": true, "address": pin_bg},
                            "rocket": {"available": true, "cost_atomic": 1_000_000, "max_launches": 2, "buyable_remaining": 2},
                        }),
                    )
                } else if target == "/api/rocket/invoice" {
                    let n = inv_bg.fetch_add(1, Ordering::SeqCst) + 1;
                    (
                        "",
                        json!({
                            "ok": true,
                            "mode": "live",
                            "invoice_id": format!("inv_deadline_{n:02}"),
                            "pay_to": pin_bg,
                            "quantity": 1,
                            "amount_atomic": 1_000_020,
                            "amount_goose": "0.0100002",
                            "expires_in_secs": 300,
                            "in_grace": false,
                            "min_confs": 1,
                        }),
                    )
                } else if target == "/api/rocket/check" {
                    let request = serde_json::from_slice::<Value>(&request_body).unwrap();
                    let id = &request["invoice_id"];
                    let reply = match id.as_str() {
                        Some("inv_deadline_02") => json!({"ok": true, "invoice_id": id, "paid": true, "credits_granted": 1}),
                        Some("inv_deadline_03" | "inv_deadline_04" | "inv_deadline_05") => {
                            json!({"ok": true, "invoice_id": id, "paid": false, "expired": true})
                        }
                        _ => json!({"ok": false, "error": "not found"}),
                    };
                    ("", reply)
                } else if target == "/api/rocket/cancel" {
                    ("", json!({"ok": true}))
                } else {
                    ("", json!({"ok": false, "error": "not found"}))
                };
                let body = body.to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{extra_hdr}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let dir = test_dir("rocket-deadline");
        let w = Backend::open_with_faucet_test_payments(
            Config {
                edition: Some(Edition::Mini),
                data: dir.clone(),
                net: "goosecoin-3-test".into(),
                test_params: vec![],
                genesis_time: Some(1_800_000_000),
                peers: vec![],
                pool_url: Some(node_url.clone()),
                allow_private_peers: true,
            },
            true,
            Some(crate::faucet::DevOverride {
                origin: faucet_url.clone(),
                address: pinned.clone(),
                rocket_unit_base: None,
            }),
        )
        .unwrap();
        assert_eq!(w.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], true);
        assert_eq!(w.call("faucet.status", &json!({}))["ok"], true);

        // 1. Send an ordinary transaction (stays pending at nonce=0 while node_nonce=0).
        let ord = w.call("wallet.send", &json!({"to": other, "amount": "0.1"}));
        assert_eq!(ord["ok"], true, "{ord}");
        assert_eq!(post_count.load(Ordering::SeqCst), 1);

        // 2. Prepare a rocket order and attempt wallet.send -> MUST refuse while earlier send is pending!
        let inv1 = w.call("faucet.rocket.invoice", &json!({"quantity": 1}));
        assert_eq!(inv1["ok"], true, "{inv1}");
        let h1 = inv1["invoice"].as_str().unwrap().to_string();
        let prep1 = w.call("faucet.prepare", &json!({"kind": "rocket", "invoice": h1}));
        assert_eq!(prep1["ok"], true, "{prep1}");
        let rk_queued = w.call(
            "wallet.send",
            &json!({
                "to": pinned,
                "amount": prep1["amount_goose"],
                "review_id": prep1["review_id"],
            }),
        );
        assert_eq!(rk_queued["ok"], false, "rocket send behind earlier pending send must fail: {rk_queued}");
        assert!(
            rk_queued["error"].as_str().unwrap_or("").contains("earlier pending send"),
            "{rk_queued}"
        );
        assert_eq!(post_count.load(Ordering::SeqCst), 1, "must not broadcast queued rocket payment");
        // Reservation dropped cleanly -> invoice can still be cancelled!
        assert_eq!(w.call("faucet.rocket.cancel", &json!({"invoice": h1}))["ok"], true);

        // 3. Mark ordinary send mined (node_nonce=1) so no pending sends remain.
        mined_txids.lock().unwrap().insert(ord["id"].as_str().unwrap().to_string());
        node_nonce.store(1, Ordering::SeqCst);
        w.tick();

        // 4. Pay a fresh rocket invoice while POST /api/tx drops connection -> saved pending with deadline!
        let inv2 = w.call("faucet.rocket.invoice", &json!({"quantity": 1}));
        let h2 = inv2["invoice"].as_str().unwrap().to_string();
        let prep2 = w.call("faucet.prepare", &json!({"kind": "rocket", "invoice": h2}));
        post_drop.store(true, Ordering::SeqCst);
        let rk_sent = w.call(
            "wallet.send",
            &json!({
                "to": pinned,
                "amount": prep2["amount_goose"],
                "review_id": prep2["review_id"],
            }),
        );
        assert_eq!(rk_sent["ok"], true, "{rk_sent}");
        let rk_txid = rk_sent["id"].as_str().unwrap().to_string();
        assert_eq!(post_count.load(Ordering::SeqCst), 2);

        // Before deadline: resend() DOES re-offer post_tx once.
        w.offer_sends_again_now();
        w.tick();
        assert_eq!(post_count.load(Ordering::SeqCst), 3, "unexpired rocket order should retry once");

        // Fast-forward rocket order past its persisted deadline while the node ALREADY has it waiting:
        // resend() MUST NOT call post_tx, and MUST keep tracking it while Waiting -> InBlock!
        *waiting_txid.lock().unwrap() = Some(rk_txid.clone());
        {
            let mut i = lock(&w.inner);
            let item = i
                .activity
                .items
                .iter_mut()
                .find(|x| x.id.as_deref() == Some(rk_txid.as_str()))
                .expect("rocket activity row");
            assert!(item.faucet_invoice_expires_at.is_some(), "deadline must be stored on Activity item");
            item.faucet_invoice_expires_at = Some(now().saturating_sub(5));
            i.activity.save(&w.cfg.data).unwrap();
        }
        w.offer_sends_again_now();
        w.tick();
        assert_eq!(
            post_count.load(Ordering::SeqCst),
            3,
            "expired rocket order MUST NEVER be rebroadcast by resend()"
        );

        // Once that already-submitted expired rocket tx mines, tracker settles it!
        *waiting_txid.lock().unwrap() = None;
        mined_txids.lock().unwrap().insert(rk_txid.clone());
        node_nonce.store(2, Ordering::SeqCst);
        w.tick();
        let act = w.call("wallet.activity", &json!({}));
        let row = act["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"].as_str() == Some(rk_txid.as_str()))
            .unwrap();
        assert_eq!(row["status"], "in block 200", "already-submitted expired rocket tx must still track to confirmation");
        let blocked = w.call("faucet.rocket.invoice", &json!({"quantity": 1}));
        assert_eq!(blocked["ok"], false, "the prior order still awaits faucet confirmation: {blocked}");
        let confirmed = w.call("faucet.rocket.check", &json!({"invoice": h2}));
        assert_eq!(confirmed["paid"], true, "{confirmed}");

        // 5. Expired rocket order that NEVER reached the node (status=unknown, node_nonce == 2),
        //    with BOTH a stale lower pending row (nonce=0 < node_nonce=2) AND an ordinary send
        //    already queued behind the rocket (nonce=3):
        //    In ONE resend() sweep:
        //      - expired rocket (nonce=2) MUST NOT be reposted and MUST become refused (invoice_expired),
        //        not blocked by the stale nonce=0 row;
        //      - queued ordinary send (nonce=3) gets E_TX_NONCE from the nonce-checking mock node and
        //        MUST ALSO clear as refused (E_TX_NONCE) in the very same sweep (never left stalled!);
        //      - a fresh ordinary send immediately claims freed nonce=2 and is accepted by the node!
        let inv3 = w.call("faucet.rocket.invoice", &json!({"quantity": 1}));
        assert_eq!(inv3["ok"], true, "{inv3}");
        let h3 = inv3["invoice"].as_str().unwrap().to_string();
        let prep3 = w.call("faucet.prepare", &json!({"kind": "rocket", "invoice": h3}));
        post_drop.store(true, Ordering::SeqCst);
        let rk3 = w.call(
            "wallet.send",
            &json!({
                "to": pinned,
                "amount": prep3["amount_goose"],
                "review_id": prep3["review_id"],
            }),
        );
        assert_eq!(rk3["ok"], true, "{rk3}");
        let rk3_txid = rk3["id"].as_str().unwrap().to_string();
        assert_eq!(post_count.load(Ordering::SeqCst), 4);

        // Queue TWO ordinary sends at nonces 3 and 4 behind the still-pending rocket send at nonce=2.
        post_drop.store(false, Ordering::SeqCst);
        let ord_queued = w.call("wallet.send", &json!({"to": other, "amount": "0.1"}));
        assert_eq!(ord_queued["ok"], true, "{ord_queued}");
        let ord_queued_txid = ord_queued["id"].as_str().unwrap().to_string();
        assert_eq!(post_count.load(Ordering::SeqCst), 5);
        let ord_queued_2 = w.call("wallet.send", &json!({"to": other, "amount": "0.1"}));
        assert_eq!(ord_queued_2["ok"], true, "{ord_queued_2}");
        let ord_queued_2_txid = ord_queued_2["id"].as_str().unwrap().to_string();
        assert_eq!(post_count.load(Ordering::SeqCst), 6);
        let stale_txid = "aa".repeat(32);
        {
            let mut i = lock(&w.inner);
            // Inject a non-expired stale lower OnItsWay row at nonce=0 (< node_nonce=2) that stays pending
            // across the sweep, proving a lower stale row cannot block nonce=2 from releasing as invoice_expired.
            i.activity.items.push(crate::store::Item {
                kind: "sent".into(),
                amount: 5_000_000,
                fee: 1_000_000,
                other: Some(other.clone()),
                id: Some(stale_txid.clone()),
                nonce: Some(0),
                height: None,
                time: now().saturating_sub(1200),
                status: crate::tracker::Status::OnItsWay,
                raw: Some("00".into()),
                absorbed: false,
                send_intents: vec![],
                faucet_invoice: None,
                faucet_invoice_expires_at: None,
                faucet_sender: None,
                refusal_check: None,
                offer_tip: None,
            });
            let item = i
                .activity
                .items
                .iter_mut()
                .find(|x| x.id.as_deref() == Some(rk3_txid.as_str()))
                .expect("rk3 activity row");
            item.faucet_invoice_expires_at = Some(now().saturating_sub(5));
            i.activity.save(&w.cfg.data).unwrap();
        }
        w.offer_sends_again_now();
        w.tick();
        // Stale non-expired row (nonce=0) + 2 queued ordinary sends (nonces 3 & 4) post (6 -> 9); expired rk3 MUST NOT post!
        assert_eq!(post_count.load(Ordering::SeqCst), 9, "expired rocket tx must not be reposted");
        let act3 = w.call("wallet.activity", &json!({}));
        let row_stale = act3["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"].as_str() == Some(stale_txid.as_str()))
            .unwrap();
        assert_eq!(row_stale["status"], "on its way", "stale lower row stayed pending throughout the sweep");
        let row3 = act3["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"].as_str() == Some(rk3_txid.as_str()))
            .unwrap();
        assert_eq!(row3["status"], "refused (invoice_expired)");
        let row_q = act3["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"].as_str() == Some(ord_queued_txid.as_str()))
            .unwrap();
        assert_eq!(
            row_q["status"],
            "refused (E_TX_NONCE)",
            "first queued ordinary send must clear in the same resend sweep once expired rocket releases nonce"
        );
        let row_q2 = act3["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"].as_str() == Some(ord_queued_2_txid.as_str()))
            .unwrap();
        assert_eq!(
            row_q2["status"],
            "refused (E_TX_NONCE)",
            "second queued ordinary send must also clear in the same resend sweep"
        );

        // Sending to `other` without `again_ok` triggers the safer-sends double-pay guard; confirming with `again_ok`
        // immediately claims freed nonce=2 and is accepted by the nonce-checking node!
        let ord2_guarded = w.call("wallet.send", &json!({"to": other, "amount": "0.1"}));
        assert_eq!(ord2_guarded["ok"], false, "safer-sends guard must require again_ok: {ord2_guarded}");
        assert!(
            ord2_guarded["error"].as_str().unwrap_or("").contains("refused an earlier send"),
            "{ord2_guarded}"
        );
        let ord2 = w.call("wallet.send", &json!({"to": other, "amount": "0.1", "again_ok": true}));
        assert_eq!(ord2["ok"], true, "ordinary send after expired rocket refusal must succeed at nonce 2: {ord2}");
        assert_eq!(post_count.load(Ordering::SeqCst), 10);
        mined_txids.lock().unwrap().insert(ord2["id"].as_str().unwrap().to_string());
        node_nonce.store(3, Ordering::SeqCst);
        w.tick();

        // Remove the synthetic stale row before step 6 so post_count stays strictly isolated to rk4.
        {
            let mut i = lock(&w.inner);
            i.activity.items.retain(|x| x.id.as_deref() != Some(stale_txid.as_str()));
            i.activity.save(&w.cfg.data).unwrap();
        }

        // 6. Expired rocket order whose nonce was taken elsewhere (node_nonce > n, unknown):
        //    resend() detects nonce_used_elsewhere WITHOUT calling post_tx!
        let blocked = w.call("faucet.rocket.invoice", &json!({"quantity": 1}));
        assert_eq!(blocked["ok"], false, "local refusal still awaits faucet confirmation: {blocked}");
        let check = w.call("faucet.rocket.check", &json!({"invoice": h3}));
        assert_eq!(check["confirmation_unavailable"], true, "{check}");
        let dismiss = w.call("faucet.rocket.cancel", &json!({"invoice": h3}));
        assert_eq!(dismiss["dismissed"], true, "{dismiss}");
        let inv4 = w.call("faucet.rocket.invoice", &json!({"quantity": 1}));
        let h4 = inv4["invoice"].as_str().unwrap().to_string();
        let prep4 = w.call("faucet.prepare", &json!({"kind": "rocket", "invoice": h4}));
        post_drop.store(true, Ordering::SeqCst);
        let rk4 = w.call(
            "wallet.send",
            &json!({
                "to": pinned,
                "amount": prep4["amount_goose"],
                "review_id": prep4["review_id"],
                "again_ok": true,
            }),
        );
        assert_eq!(rk4["ok"], true, "{rk4}");
        let rk4_txid = rk4["id"].as_str().unwrap().to_string();
        assert_eq!(post_count.load(Ordering::SeqCst), 11);
        {
            let mut i = lock(&w.inner);
            let item = i
                .activity
                .items
                .iter_mut()
                .find(|x| x.id.as_deref() == Some(rk4_txid.as_str()))
                .expect("rk4 activity row");
            item.faucet_invoice_expires_at = Some(now().saturating_sub(5));
            i.activity.save(&w.cfg.data).unwrap();
        }
        node_nonce.store(4, Ordering::SeqCst);
        w.offer_sends_again_now();
        w.tick();
        assert_eq!(post_count.load(Ordering::SeqCst), 11, "expired rocket tx must not call post_tx");
        let act4 = w.call("wallet.activity", &json!({}));
        let row4 = act4["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"].as_str() == Some(rk4_txid.as_str()))
            .unwrap();
        assert_eq!(row4["status"], "refused (nonce_used_elsewhere)");

        // 7. Older light-wallet pool without GET /api/tx?id= (Fail::NoCall):
        //    new rocket payments are refused before broadcast, and an existing expired rocket tx
        //    is NOT falsely marked invoice_expired while lookup is unavailable.
        let check = w.call("faucet.rocket.check", &json!({"invoice": h4}));
        assert_eq!(check["confirmation_unavailable"], true, "{check}");
        let dismiss = w.call("faucet.rocket.cancel", &json!({"invoice": h4}));
        assert_eq!(dismiss["dismissed"], true, "{dismiss}");
        let inv5 = w.call("faucet.rocket.invoice", &json!({"quantity": 1}));
        let h5 = inv5["invoice"].as_str().unwrap().to_string();
        let prep5 = w.call("faucet.prepare", &json!({"kind": "rocket", "invoice": h5}));
        post_drop.store(true, Ordering::SeqCst);
        let rk5 = w.call(
            "wallet.send",
            &json!({
                "to": pinned,
                "amount": prep5["amount_goose"],
                "review_id": prep5["review_id"],
                "again_ok": true,
            }),
        );
        assert_eq!(rk5["ok"], true, "{rk5}");
        let rk5_txid = rk5["id"].as_str().unwrap().to_string();
        assert_eq!(post_count.load(Ordering::SeqCst), 12);
        {
            let mut i = lock(&w.inner);
            let item = i
                .activity
                .items
                .iter_mut()
                .find(|x| x.id.as_deref() == Some(rk5_txid.as_str()))
                .expect("rk5 activity row");
            item.faucet_invoice_expires_at = Some(now().saturating_sub(5));
            i.activity.save(&w.cfg.data).unwrap();
        }
        tx_lookup_missing.store(true, Ordering::SeqCst);
        w.offer_sends_again_now();
        w.tick();
        assert_eq!(post_count.load(Ordering::SeqCst), 12, "expired rocket tx must not repost on NoCall");
        let act5 = w.call("wallet.activity", &json!({}));
        let row5 = act5["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"].as_str() == Some(rk5_txid.as_str()))
            .unwrap();
        assert_eq!(
            row5["status"], "on its way",
            "expired rocket tx must not be falsely released when pool lacks /api/tx"
        );
        // half an hour after the deadline it no longer holds up the sends behind it
        lock(&w.inner).activity.items.iter_mut().find(|x| x.id.as_deref() == Some(rk5_txid.as_str())).unwrap().faucet_invoice_expires_at =
            Some(now() - 1801);
        w.offer_sends_again_now();
        w.tick();
        let act5 = w.call("wallet.activity", &json!({}));
        let row5 = act5["items"].as_array().unwrap().iter().find(|x| x["id"].as_str() == Some(rk5_txid.as_str())).unwrap();
        assert_eq!(row5["status"], "refused (invoice_expired)", "{act5}");

        // Clear rk5 so next rocket send is not behind an earlier send, then confirm new rocket payment is refused on NoCall pool.
        let check = w.call("faucet.rocket.check", &json!({"invoice": h5}));
        assert_eq!(check["confirmation_unavailable"], true, "{check}");
        let dismiss = w.call("faucet.rocket.cancel", &json!({"invoice": h5}));
        assert_eq!(dismiss["dismissed"], true, "{dismiss}");
        {
            let mut i = lock(&w.inner);
            i.activity.items.retain(|x| x.id.as_deref() != Some(rk5_txid.as_str()));
            i.activity.save(&w.cfg.data).unwrap();
        }
        let inv6 = w.call("faucet.rocket.invoice", &json!({"quantity": 1}));
        let h6 = inv6["invoice"].as_str().unwrap().to_string();
        let prep6 = w.call("faucet.prepare", &json!({"kind": "rocket", "invoice": h6}));
        let rk6 = w.call(
            "wallet.send",
            &json!({
                "to": pinned,
                "amount": prep6["amount_goose"],
                "review_id": prep6["review_id"],
                "again_ok": true,
            }),
        );
        assert_eq!(rk6["ok"], false, "rocket send on pool without /api/tx must be refused: {rk6}");
        assert!(
            rk6["error"].as_str().unwrap_or("").contains("cannot verify rocket payments"),
            "{rk6}"
        );
        assert_eq!(post_count.load(Ordering::SeqCst), 12, "must not broadcast rocket on unsupported pool");

        w.close();
        node_stop.store(true, Ordering::SeqCst);
        faucet_stop.store(true, Ordering::SeqCst);
        let _ = node_srv.join();
        let _ = faucet_srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
