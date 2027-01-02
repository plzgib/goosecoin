//! What the app keeps besides the key file: `settings.json` (the two settings and the pool) and
//! `activity.json` (the sends this wallet made and what it saw come in). Small JSON files a person
//! can read; nothing secret is in them.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};

use crate::tracker::Status;

pub const ACTIVITY_MAX: usize = 200;
pub const TOTALS_MAX: usize = 8;
/// How many blocks to wait for money taken back by a replaced block to return.
pub const OWED_BLOCKS: u64 = 100;
/// How many recent looks are kept to check for replaced blocks.
pub const TRAIL: usize = 4;
/// The signed bytes kept for sends in a block (so that a reorganisation can offer them again) or refused take at most
/// this much of activity.json: the oldest are let go first, so the file stays well under what is read back.
const RAW_KEPT_MAX: usize = 400_000;
/// activity.json is read back up to this size. A wallet before 1.0.2 reads only 1 MiB and starts afresh past it,
/// so a save stays under ACTIVITY_WRITE_MAX: the signed bytes of the deepest sends in a block go first.
const ACTIVITY_READ_MAX: usize = 4 << 20;
const ACTIVITY_WRITE_MAX: usize = 900_000;
/// Copies of a damaged activity.json kept beside it (the newest; older ones go).
const DAMAGED_KEPT: usize = 5;

/// A language code as the screens' packs name them: "en", "zh-CN", "pt-BR" (2 or 3 small letters, then optionally
/// a dash and 2 to 4 letters). Which packs exist is the screens' business; the wallet only keeps the code.
pub fn language_ok(l: &str) -> bool {
    let (a, b) = l.split_once('-').unwrap_or((l, ""));
    (2..=3).contains(&a.len())
        && a.bytes().all(|c| c.is_ascii_lowercase())
        && (b.is_empty() || ((2..=4).contains(&b.len()) && b.bytes().all(|c| c.is_ascii_alphabetic())))
}

/// The tray menu's two words (Open, Quit) in the screens' language; English for a language with none here.
/// A new language pack adds its line.
pub fn tray_words(language: &str) -> (&'static str, &'static str) {
    match language {
        "zh-CN" => ("打开", "退出"),
        "ar" => ("فتح", "خروج"),
        "ur" => ("کھولیں", "باہر نکلیں"),
        "es" => ("Abrir", "Salir"),
        "fr" => ("Ouvrir", "Quitter"),
        "pt-BR" => ("Abrir", "Sair"),
        "ru" => ("Открыть", "Выйти"),
        "id" => ("Buka", "Keluar"),
        "hi" => ("खोलें", "बाहर निकलें"),
        "bn" => ("খুলুন", "প্রস্থান"),
        _ => ("Open", "Quit"),
    }
}

pub struct Settings {
    pub threads: usize,
    pub proxy: String,
    pub start_mining: bool,
    /// A wallet without a password opens at every start of the program and mines, with nobody there, after a power cut
    /// too. Off by default; a password on the wallet turns it off.
    pub open_alone: bool,
    /// Pop a toast for every mining, goose pool and science vault payout (off by default: a toast stays for a receive from another wallet).
    pub mining_toasts: bool,
    /// The wallet locks itself after IDLE_LOCK_SECONDS without use, as the Lock button does. Off by default.
    pub idle_lock: bool,
    /// Closing the window leaves the wallet running in the system tray (on by default); off: closing quits.
    pub keep_in_tray: bool,
    /// The screens' language (issue #115): "en" (the default) or a language pack's code such as "zh-CN".
    pub language: String,
    /// The first close to the tray has said, once, that the wallet is still running (never shown again).
    pub tray_hint_seen: bool,
    /// The person pressed Play on the Faucet tab's first screen: the tab may talk to the faucet's server.
    pub faucet_seen: bool,
    /// The wallet runs its own node (Full) instead of using the goose pool's (light mode).
    pub own_node: bool,
    /// Classic mining: mine as wallet 1.0.0 did (no huge pages, no pipelining). Off by default.
    pub classic_mining: bool,
    pub pool_url: String,
    /// The person chose to mine solo: the default goose pool is not filled in again at the next start.
    pub solo: bool,
    /// GPU science: the person's own switch, which nothing in the wallet overrides.
    pub gpu_on: bool,
    pub paused_until: u64,
    pub pause_on_battery: bool,
    pub temp_limit_c: u64,
    /// How much of the time the science client's GPU task runs, 30 to 100 (100: all of it). It is a dial
    /// only: it never turns science on, never ends a pause, and nothing in the wallet changes it back.
    pub gpu_pct: u64,
    /// BOINC's GPU is stopped by the wallet (so the wallet may give it back).
    pub science_held: bool,
    /// The Kessler@Home user ID the person asked to link to this wallet (0: none).
    pub sci_user: u32,
    /// The fetchers' web addresses that link requests go to (08 §10); none on the test network yet.
    pub fetchers: Vec<String>,
    /// 64 hex: the person's other wallet that this wallet's Kessler account may move to without a
    /// cancel (08 §10.4: "an owner who means to do this gives the old wallet the new address first").
    pub allow_move_to: String,
    /// The weekly schedule (issue 81): off by default.
    pub schedule_on: bool,
    pub schedule: Vec<crate::schedule::Change>,
    /// When the change that last acted began, in local minutes (`schedule::began`), so that it acts once.
    pub schedule_done: i64,
    /// A wallet runs on this folder: set once a start is complete, cleared by the quit (`Backend::close`). Found
    /// set at a start, the last run ended without a quit (a crash, a kill, a power cut), and that start turns
    /// nothing on by itself (#158). A file from before this existed has none: it reads as a quit.
    pub running: bool,
    /// Set by a start that found `running`: what was set before the crash ("start mining when the wallet opens",
    /// the weekly schedule) starts no mining until the person's next own turn-on (they start mining, turn science
    /// on, or switch one of the two on). Kept over a quit and a restart: only the person ends it. With
    /// `open_alone` on it is set only when the run that crashed was `on_trial`.
    pub mining_waits: bool,
    /// This run opened the wallet and mined with nobody there, and has not lasted 10 minutes yet (`Backend::ran_for`).
    pub on_trial: bool,
    /// Not kept in the file: why settings.json could not be read at this start. The values here are then a new
    /// wallet's, not the person's: nothing is written over the file, the wallet stays offline and does not mine, until
    /// the person has looked at them (`take_over`).
    pub unread: Option<String>,
}

fn pretty_len(v: &Value) -> usize {
    serde_json::to_string_pretty(v).map_or(0, |t| t.len() + 1)
}

/// Whole or not at all, synced: a power cut never leaves an empty settings file (see goose_update::save).
fn write(path: &Path, v: &Value) -> Result<(), String> {
    goose_update::save(path, (serde_json::to_string_pretty(v).unwrap() + "\n").as_bytes())
}

/// What a save cut short left in the data folder: temporary files more than an hour old, and the names
/// earlier versions used.
fn clean_leftovers(dir: &Path) {
    for f in ["settings.json", "activity.json", "update.json"] {
        goose_update::clean_beside(&dir.join(f), "tmp");
    }
    for f in ["settings.tmp", "activity.tmp", "update.tmp"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
}

/// A file that another program holds for a moment (a virus scan, a sync folder) is tried again for a second.
pub(crate) fn read_patiently(path: &Path) -> std::io::Result<Vec<u8>> {
    for _ in 0..10 {
        match std::fs::read(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(std::time::Duration::from_millis(100)),
            r => return r,
        }
    }
    std::fs::read(path)
}

/// settings.json as it is: `Ok(None)` when there is none, `Err` with the reason when it is there but cannot be used, or
/// when it went and only its old copy is left (`take_over` was cut off between the two).
fn read_settings(dir: &Path) -> Result<Option<Value>, String> {
    match read_patiently(&dir.join("settings.json")) {
        Ok(t) => parse_settings(&t).map(Some).ok_or("settings.json is damaged".into()),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("cannot read settings.json: {e}")),
        Err(_) if dir.join("wallet.key").exists() && names(dir).any(|f| f.starts_with("settings.json.damaged-")) => {
            Err("settings.json is gone, and only an old copy of it is left".into())
        }
        Err(_) => Ok(None),
    }
}

/// The names of the files in `dir`.
fn names(dir: &Path) -> impl Iterator<Item = String> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().to_string())
}

/// The settings in `t`, or None when they are damaged.
fn parse_settings(t: &[u8]) -> Option<Value> {
    if t.len() > 1 << 20 {
        return None;
    }
    // some editors put a mark (a BOM) in front of the text: the text is as good without it
    let v: Value = serde_json::from_slice(t.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(t)).ok()?;
    // a setting of another kind than `save` writes would read as if the person had chosen nothing: no proxy, say
    let kind = |keys: &[&str], ok: fn(&Value) -> bool| keys.iter().all(|k| v.get(k).is_none_or(ok));
    let good = v.is_object()
        && kind(&["proxy", "pool_url", "language", "allow_move_to"], Value::is_string)
        && kind(&["start_mining", "idle_lock", "keep_in_tray", "own_node", "solo", "gpu_on"], Value::is_boolean)
        && kind(&["pause_on_battery", "on_trial", "science_held", "schedule_on", "mining_toasts"], Value::is_boolean)
        && kind(&["tray_hint_seen", "faucet_seen", "classic_mining", "running", "mining_waits", "open_alone"], Value::is_boolean)
        && kind(&["threads", "paused_until", "temp_limit_c", "gpu_pct", "sci_user"], Value::is_u64)
        && kind(&["schedule_done"], Value::is_i64)
        && kind(&["fetchers", "schedule"], Value::is_array);
    good.then_some(v)
}

/// Keeps `bytes`, what `file` in `dir` held, as `<file>.damaged-<seconds>` beside it (synced and checked). A copy with
/// the same bytes from an earlier try, under any name, is used again. Returns the copy's file name.
pub(crate) fn keep_bytes(dir: &Path, file: &str, bytes: &[u8]) -> Result<String, String> {
    let start = format!("{file}.damaged-");
    for f in names(dir) {
        if f.starts_with(&start) && std::fs::read(dir.join(&f)).is_ok_and(|b| b == bytes) {
            return Ok(f);
        }
    }
    let name = free_name(dir, &start);
    goose_update::save(&dir.join(&name), bytes)?;
    Ok(name)
}

/// `<start><seconds>`, with a number behind it when that name is taken: other bytes kept in this second stay.
fn free_name(dir: &Path, start: &str) -> String {
    let t = crate::backend::now();
    let mut name = format!("{start}{t}");
    let mut k = 0;
    while dir.join(&name).exists() {
        k += 1;
        name = format!("{start}{t}-{k}");
    }
    name
}

impl Settings {
    /// Writes no setting (`--check` relies on it): a key no wallet uses any more leaves the file with the next `save`.
    pub fn load(dir: &Path) -> Settings {
        clean_leftovers(dir);
        let (v, unread) = match read_settings(dir) {
            Ok(v) => (v, None),
            Err(why) => (None, Some(why)),
        };
        // a wallet with no settings file yet is new: mining stays off until the person turns it on. A settings
        // file from before this setting existed keeps what it always had (on). With a file that cannot be read the
        // person may have turned it off: it stays off.
        let mining_default = v.is_some();
        let v = v.unwrap_or(Value::Null);
        Settings {
            threads: v.get("threads").and_then(Value::as_u64).unwrap_or(1) as usize,
            proxy: v.get("proxy").and_then(Value::as_str).unwrap_or("").to_string(),
            start_mining: v.get("start_mining").and_then(Value::as_bool).unwrap_or(mining_default),
            open_alone: v.get("open_alone").and_then(Value::as_bool).unwrap_or(false),
            mining_toasts: v.get("mining_toasts").and_then(Value::as_bool).unwrap_or(false),
            idle_lock: v.get("idle_lock").and_then(Value::as_bool).unwrap_or(false),
            keep_in_tray: v.get("keep_in_tray").and_then(Value::as_bool).unwrap_or(true),
            language: v
                .get("language")
                .and_then(Value::as_str)
                .filter(|l| language_ok(l))
                .unwrap_or("en")
                .to_string(),
            tray_hint_seen: v.get("tray_hint_seen").and_then(Value::as_bool).unwrap_or(false),
            faucet_seen: v.get("faucet_seen").and_then(Value::as_bool).unwrap_or(false),
            own_node: v.get("own_node").and_then(Value::as_bool).unwrap_or(false),
            classic_mining: v.get("classic_mining").and_then(Value::as_bool).unwrap_or(false),
            pool_url: v.get("pool_url").and_then(Value::as_str).unwrap_or("").to_string(),
            solo: v.get("solo").and_then(Value::as_bool).unwrap_or(false),
            gpu_on: v.get("gpu_on").and_then(Value::as_bool).unwrap_or(false),
            paused_until: v.get("paused_until").and_then(Value::as_u64).unwrap_or(0),
            pause_on_battery: v.get("pause_on_battery").and_then(Value::as_bool).unwrap_or(true),
            temp_limit_c: v
                .get("temp_limit_c")
                .and_then(Value::as_u64)
                .unwrap_or(80)
                .clamp(60, 95),
            gpu_pct: v.get("gpu_pct").and_then(Value::as_u64).unwrap_or(100).clamp(30, 100),
            science_held: v.get("science_held").and_then(Value::as_bool).unwrap_or(false),
            sci_user: v
                .get("sci_user")
                .and_then(Value::as_u64)
                .and_then(|u| u32::try_from(u).ok())
                .unwrap_or(0),
            fetchers: v
                .get("fetchers")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).take(8).map(String::from).collect())
                .unwrap_or_default(),
            allow_move_to: v
                .get("allow_move_to")
                .and_then(Value::as_str)
                .filter(|a| a.len() == 64 && a.bytes().all(|c| c.is_ascii_hexdigit()))
                .unwrap_or("")
                .to_ascii_lowercase(),
            schedule_on: v.get("schedule_on").and_then(Value::as_bool).unwrap_or(false),
            schedule: crate::schedule::load(v.get("schedule")),
            schedule_done: v.get("schedule_done").and_then(Value::as_i64).unwrap_or(0),
            running: v.get("running").and_then(Value::as_bool).unwrap_or(false),
            mining_waits: v.get("mining_waits").and_then(Value::as_bool).unwrap_or(false),
            on_trial: v.get("on_trial").and_then(Value::as_bool).unwrap_or(false),
            unread,
        }
    }

    /// The person has looked at the settings that stand in for a file that could not be read (`unread`): that file is
    /// kept aside under another name, and these are written in its place. When either does not work, nothing changes.
    pub fn take_over(&mut self, dir: &Path) -> Result<(), String> {
        let Some(why) = self.unread.take() else { return self.save(dir) };
        let path = dir.join("settings.json");
        let done = match std::fs::read(&path) {
            // the program that held it let go: the person's own settings, with their proxy, are in it
            Ok(b) if parse_settings(&b).is_some() => Err(
                "settings.json can be read again: quit the wallet and open it again, and your own settings are back. \
                 Nothing was changed."
                    .into(),
            ),
            Ok(b) => keep_bytes(dir, "settings.json", &b).and_then(|_| self.save(dir)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.save(dir),
            // it still cannot be read, so it cannot be copied: it gets the other name itself
            Err(_) => {
                let aside = dir.join(free_name(dir, "settings.json.damaged-"));
                std::fs::rename(&path, &aside)
                    .map_err(|e| {
                        format!("another program may be holding settings.json: close it and try again ({e}). Nothing was changed.")
                    })
                    .and_then(|_| {
                        self.save(dir).inspect_err(|_| {
                            let _ = std::fs::rename(&aside, &path);
                        })
                    })
            }
        };
        if done.is_err() {
            self.unread = Some(why);
        }
        done
    }

    /// Writes settings.json. Never over a file that could not be read (`unread`): the values then stay in memory.
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        if self.unread.is_some() {
            return Ok(());
        }
        write(
            &dir.join("settings.json"),
            &json!({"threads": self.threads, "proxy": self.proxy, "start_mining": self.start_mining, "mining_toasts": self.mining_toasts, "idle_lock": self.idle_lock, "keep_in_tray": self.keep_in_tray, "language": self.language, "tray_hint_seen": self.tray_hint_seen, "faucet_seen": self.faucet_seen, "own_node": self.own_node, "classic_mining": self.classic_mining,
                    "pool_url": self.pool_url, "solo": self.solo, "gpu_on": self.gpu_on, "paused_until": self.paused_until,
                    "pause_on_battery": self.pause_on_battery, "temp_limit_c": self.temp_limit_c, "gpu_pct": self.gpu_pct,
                    "science_held": self.science_held, "sci_user": self.sci_user, "fetchers": self.fetchers,
                    "allow_move_to": self.allow_move_to, "schedule_on": self.schedule_on,
                    "schedule": crate::schedule::to_json(&self.schedule), "schedule_done": self.schedule_done,
                    "running": self.running, "mining_waits": self.mining_waits, "open_alone": self.open_alone,
                    "on_trial": self.on_trial}),
        )
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub kind: String, // "sent", "received", "closed" (while the wallet was closed), "mined", "payout", "pool" or "vault"
    pub amount: u64,
    pub fee: u64,
    pub other: Option<String>,
    pub id: Option<String>,
    pub nonce: Option<u64>,
    pub height: Option<u64>,
    pub offer_tip: Option<u64>,
    pub time: u64,
    pub status: Status, // "on its way", "in block N", "refused (CODE)"
    pub refusal_check: Option<RefusalCheck>,
    /// The signed send while it is on its way, and until its block is deep (hex, public once sent): sent
    /// again if a node lost it or a reorganisation dropped it. A refused one keeps it while it may still land
    /// (`Backend::refused_may_land`).
    pub raw: Option<String>,
    /// A later receipt for this send must not count its cost and number again.
    pub absorbed: bool,
    /// Local confirmation ids prefixed with the sender address in hex.
    pub send_intents: Vec<String>,
    /// Sender of a rocket payment, kept when its signed bytes are pruned or no send intent was supplied.
    pub faucet_sender: Option<String>,
    /// Optional faucet rocket invoice identifier durably bound to a sent payment before broadcast.
    pub faucet_invoice: Option<String>,
    /// Optional unix deadline (seconds) after which a pending faucet rocket payment is no longer
    /// freshly rebroadcast by the ordinary retry loop (still tracked if already submitted).
    pub faucet_invoice_expires_at: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
pub struct RefusalCheck {
    pub until: u64,
    pub position: u64,
    /// The node answered unknown at or after the deadline.
    pub closed: bool,
}

impl Item {
    // Older files infer this from the account number. A partial look can take a send back
    // out of the balance without moving that number, so save the exception on that send.
    fn absorbed_by_default(&self, seen: Option<&Seen>) -> bool {
        self.kind == "sent" && (self.status.is_pending() || self.status.refused_over_number())
            && self.nonce.zip(seen).is_some_and(|(n, s)| n < s.nonce)
    }

    /// Earlier 1.0.9 sends can also identify their sender by a send intent or the signed bytes.
    pub fn faucet_payment_sender(&self) -> Option<&str> {
        self.faucet_sender.as_deref()
            .or_else(|| self.send_intents.first().and_then(|intent| intent.get(..64)))
            .or_else(|| self.raw.as_deref().and_then(|raw| raw.get(2..66)))
    }

    /// A send of `me`: the list is one per data folder, and another wallet may have been used in it. A line does not
    /// say whose it is, but its signed bytes do (01 §7.1: the type, then the sender).
    pub fn sent_by(&self, me: &goose_rules::hash::Addr) -> bool {
        let me = goose_rules::codec::to_hex(me);
        self.kind == "sent" && self.raw.as_ref().is_none_or(|r| r.get(2..66) == Some(me.as_str()))
    }

    /// A refused send that may land all the same (`Backend::refused_may_land`).
    pub fn may_land(&self) -> bool {
        matches!(self.status, Status::Refused(_)) && self.raw.is_some()
    }
}

/// The balance and number this wallet last saw for its address, kept with Activity so that the first look
/// after a start can tell what came in while the wallet was closed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub addr: String,
    pub balance: u64,
    pub nonce: u64,
    /// Recorded payment changes since this balance baseline.
    pub pending_balance: PendingBalance,
    /// The chain height of that look: a node that is behind never replaces a later look.
    pub height: u64,
    /// The id of that look's block, empty when it was not known.
    pub tip: String,
    /// The recent looks with known block ids, oldest first.
    pub trail: Vec<Mark>,
    /// Money already listed that a replaced block took back.
    pub owed: u64,
    /// The height when the amount owed last grew.
    pub owed_at: u64,
    /// How much of the debt could be from mining listed within the reorg limit.
    pub owed_mined: u64,
    /// How much uncertain mining income to list as received.
    pub doubt: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PendingBalance {
    pub out: i128,
    pub nonce_delta: i128,
}

/// A past look's block and the mining and pool payouts it explained before debts and doubt were taken out.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub height: u64,
    pub id: String,
    pub mining: u64,
}

pub fn valid_tip(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn trail_of(v: &Value) -> Option<Vec<Mark>> {
    let list = v.as_array().filter(|a| a.len() <= TRAIL)?;
    let mut trail: Vec<Mark> = Vec::new();
    for x in list {
        let height = x.get("height")?.as_str()?.parse().ok()?;
        let id = x.get("id")?.as_str().filter(|id| valid_tip(id))?;
        let mining = x.get("mining")?.as_str()?.parse().ok()?;
        if trail.last().is_some_and(|m| height <= m.height) {
            return None;
        }
        trail.push(Mark { height, id: id.into(), mining });
    }
    Some(trail)
}

impl Seen {
    /// Keeps this look in the trail, adding its mining to the last mark if it is at the same block.
    pub fn mark(&mut self, height: u64, tip: Option<&str>, mining: u64) {
        let Some(id) = tip else { return self.trail.clear() };
        if let Some(last) = self.trail.last_mut().filter(|m| m.id == id) {
            last.mining = last.mining.saturating_add(mining);
            return;
        }
        self.trail.retain(|m| m.height < height);
        self.trail.push(Mark { height, id: id.into(), mining });
        if self.trail.len() > TRAIL {
            self.trail.remove(0);
        }
    }

    /// Remember what a replaced block took back and how much may have come from mining.
    pub fn owe(&mut self, amount: u64, height: u64, mined: u64) {
        self.owed = self.owed.saturating_add(amount);
        self.owed_at = height;
        self.owed_mined = self.owed.min(mined);
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub since: u64,
    pub at: i64,
    pub all: [u64; 3],
    pub days: BTreeMap<i64, [u64; 3]>,
}

pub fn today(now: u64) -> i64 {
    crate::schedule::local_now().map_or((now / 86_400) as i64, |l| l.day)
}

#[derive(Default)]
pub struct Activity {
    pub items: Vec<Item>, // oldest first
    pub seen: Option<Seen>,
    pub totals: BTreeMap<String, Totals>,
    /// What the Activity tab says about the file, when something was wrong with it (`wallet.activity`'s `notice`).
    pub notice: Option<String>,
    pub unsaved: bool,
    /// activity.json could not be read (another program holds it) or a damaged one could not be copied aside:
    /// nothing is written over it. The list lives in memory, and each save tries the file again.
    hold: bool,
    /// activity.json.held could not be read, or a damaged one could not be copied aside: it is not deleted. The
    /// next save reads it again; if it still holds something this list lacks, it is renamed aside
    /// (`activity.json.damaged-<time>`), before a new held file is written or after activity.json is saved.
    held_keep: bool,
    /// The part of `notice` that is about activity.json.held, kept apart so that taking activity.json back does
    /// not drop it.
    held_note: Option<String>,
}

/// A send is never refused over this file: whatever is wrong with it, the wallet keeps working and says so.
const SAFE: &str = "Your GOOSE is safe: it is on the chain, not in this file.";

/// Reads one item; None for one that cannot be read (it is left out, and counted).
fn item_of(x: &Value) -> Option<Item> {
    let s = |k: &str| x.get(k).and_then(Value::as_str).map(str::to_string);
    let n = |k: &str| x.get(k).and_then(Value::as_str).and_then(|t| t.parse::<u64>().ok());
    let kind = s("kind")?;
    let status = Status::parse(&s("status").unwrap_or_default());
    let refusal_check = x.get("refusal_check")
        .filter(|_| kind == "sent" && status.refused_over_number())
        .and_then(|check| Some(RefusalCheck {
            until: check.get("until")?.as_str()?.parse().ok()?,
            position: check.get("position")?.as_str()?.parse().ok()?,
            // Older retry flags did not distinguish a failed lookup from a negative answer.
            closed: check.get("closed").and_then(Value::as_bool).unwrap_or(false),
        }));
    Some(Item {
        offer_tip: n("offer_tip").filter(|_| kind == "sent"),
        kind,
        amount: n("amount")?,
        fee: n("fee").unwrap_or(0),
        other: s("other"),
        id: s("id"),
        nonce: n("nonce"),
        height: n("height"),
        time: n("time").unwrap_or(0),
        status,
        refusal_check,
        raw: s("raw").filter(|r| r.len() <= 16_384 && r.bytes().all(|b| b.is_ascii_hexdigit())),
        absorbed: false,
        send_intents: x.get("send_intents")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| s.len() == 96 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_string)
            .collect(),
        faucet_sender: s("faucet_sender").filter(|sender| valid_tip(sender)),
        faucet_invoice: s("faucet_invoice").filter(|v| {
            (6..=128).contains(&v.len())
                && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        }),
        faucet_invoice_expires_at: n("faucet_invoice_expires_at").filter(|&t| t > 0),
    })
}

fn totals_of(v: &Value) -> Option<Totals> {
    let amounts = |v: &Value| {
        let [mining, pool, vault] = v.as_array()?.as_slice() else { return None };
        let n = |x: &Value| x.as_str()?.parse::<u64>().ok();
        Some([n(mining)?, n(pool)?, n(vault)?])
    };
    let since = v.get("since")?.as_str()?.parse().ok()?;
    let at = v.get("at").and_then(Value::as_str).and_then(|s| s.parse().ok()).unwrap_or(0);
    let all = amounts(v.get("all")?)?;
    let mut days = BTreeMap::new();
    for (day, v) in v.get("days")?.as_object()? {
        days.insert(day.parse().ok()?, amounts(v)?);
    }
    while days.len() > TOTALS_MAX {
        days.pop_first();
    }
    Some(Totals { since, at, all, days })
}

fn evict_total(totals: &mut BTreeMap<String, Totals>, keep: Option<&str>) {
    let oldest = totals.iter()
        .filter(|(addr, _)| Some(addr.as_str()) != keep)
        .min_by_key(|&(addr, t)| (t.days.keys().next_back().copied(), t.since, addr))
        .map(|(addr, _)| addr.clone());
    if let Some(addr) = oldest {
        totals.remove(&addr);
    }
}

/// What a read of activity.json found.
enum Read {
    Missing,
    /// Could not be read at all (held by another program, no permission): the text of the error.
    Unreadable(String),
    /// The items, last look and totals, and how many lines could not be read.
    Items(Vec<Item>, Option<Seen>, BTreeMap<String, Totals>, usize),
    Damaged,
}

fn read_activity(path: &Path) -> Read {
    let b = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read::Missing,
        Err(e) => return Read::Unreadable(e.to_string()),
    };
    if b.len() > ACTIVITY_READ_MAX {
        return Read::Damaged;
    }
    let Ok(v) = serde_json::from_slice::<Value>(&b) else {
        return Read::Damaged;
    };
    let Some(list) = v.get("items").and_then(Value::as_array) else {
        return Read::Damaged;
    };
    let seen = v.get("seen").and_then(|x| {
        let n = |k: &str| x.get(k).and_then(Value::as_str).and_then(|t| t.parse::<u64>().ok());
        let pending = |k: &str| x.get("pending_balance").and_then(|p| p.get(k))
            .and_then(Value::as_str).and_then(|n| n.parse::<i128>().ok())
            .filter(|n| n.unsigned_abs() <= u128::from(u64::MAX) * 4096)
            .unwrap_or(0);
        Some(Seen {
            addr: x.get("addr")?.as_str()?.to_string(), balance: n("balance")?, nonce: n("nonce")?, height: n("height").unwrap_or(0),
            pending_balance: PendingBalance { out: pending("out"), nonce_delta: pending("nonce_delta") },
            tip: x.get("tip").and_then(Value::as_str).filter(|id| valid_tip(id)).unwrap_or("").into(),
            trail: x.get("trail").and_then(trail_of).unwrap_or_default(),
            owed: n("owed").unwrap_or(0), owed_at: n("owed_at").unwrap_or(0),
            owed_mined: n("owed_mined").unwrap_or(0), doubt: n("doubt").unwrap_or(0),
        })
    });
    let items: Vec<Item> = list.iter().filter_map(|x| {
        let mut item = item_of(x)?;
        item.absorbed = item.absorbed_by_default(seen.as_ref()) && x.get("absorbed").and_then(Value::as_bool) != Some(false);
        Some(item)
    }).collect();
    let bad = list.len() - items.len();
    let totals = v.get("totals").and_then(Value::as_object).into_iter().flatten()
        .filter_map(|(addr, v)| totals_of(v).map(|t| (addr.clone(), t)))
        .collect();
    Read::Items(items, seen, totals, bad)
}

/// The order of copies written in one second: `damaged-<t>` first, then `damaged-<t>-1`, `-2`, ... (by number,
/// not by text: "-10" comes after "-9").
fn copy_order(f: &str) -> (u64, u64) {
    let rest = f.strip_prefix("activity.json.damaged-").unwrap_or("");
    let mut p = rest.split('-').map(|n| n.parse::<u64>().unwrap_or(0));
    (p.next().unwrap_or(0), p.next().unwrap_or(0))
}

/// The copies of a damaged activity.json beside it, newest first (by the time and number in their names: a file
/// that was renamed aside still has the time it was last written).
fn copies(dir: &Path) -> Vec<(std::time::SystemTime, String)> {
    let mut v: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(Result::ok)
                .filter_map(|e| {
                    let f = e.file_name().to_string_lossy().to_string();
                    let t = e.metadata().and_then(|m| m.modified()).ok()?;
                    f.starts_with("activity.json.damaged-").then_some((t, f))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|(t, f)| std::cmp::Reverse((copy_order(f), *t)));
    v
}

/// Copies `path` to `activity.json.damaged-<time>` beside it and checks the copy; the newest DAMAGED_KEPT stay,
/// and never the one just made goes. A file that is the same as the newest copy is not copied again (a wallet
/// started twice on one damaged file). Returns the copy's file name.
fn copy_aside(path: &Path) -> Result<String, String> {
    let dir = path.parent().ok_or("no folder")?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let had = copies(dir);
    if let Some((_, f)) = had.first() {
        if std::fs::read(dir.join(f)).is_ok_and(|b| b == bytes) {
            return Ok(f.clone());
        }
    }
    let name = new_copy_name(dir, &had);
    let to = dir.join(&name);
    std::fs::write(&to, &bytes).map_err(|e| e.to_string())?;
    if std::fs::read(&to).ok().as_deref() != Some(&bytes[..]) {
        let _ = std::fs::remove_file(&to);
        return Err("the copy did not come out the same".into());
    }
    prune_copies(dir, &had);
    Ok(name)
}

/// A name for a new copy: `activity.json.damaged-<time>`, with a number past every copy of this second, never
/// one a pruned copy had (a reused name would sort as an older one).
fn new_copy_name(dir: &Path, had: &[(std::time::SystemTime, String)]) -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let next = had.iter().filter(|(_, f)| copy_order(f).0 == t).map(|(_, f)| copy_order(f).1 + 1).max();
    let mut k = next.unwrap_or(0);
    let mut name = if k == 0 { format!("activity.json.damaged-{t}") } else { format!("activity.json.damaged-{t}-{k}") };
    while dir.join(&name).exists() {
        k += 1;
        name = format!("activity.json.damaged-{t}-{k}");
    }
    name
}

/// After a new copy is in place: only the newest DAMAGED_KEPT stay (`had` is the copies from before it).
fn prune_copies(dir: &Path, had: &[(std::time::SystemTime, String)]) {
    for (_, f) in had.iter().skip(DAMAGED_KEPT - 1) {
        let _ = std::fs::remove_file(dir.join(f));
    }
}

/// Renames `path` to `activity.json.damaged-<time>` beside it: for a file that cannot be read, so cannot be
/// copied (a rename needs no read access). Returns the new name. Older copies are left to the caller.
fn move_aside(path: &Path) -> Result<String, String> {
    let dir = path.parent().ok_or("no folder")?;
    let name = new_copy_name(dir, &copies(dir));
    std::fs::rename(path, dir.join(&name)).map_err(|e| e.to_string())?;
    Ok(name)
}

/// Where the list goes while activity.json is on hold, so that a send made then is written down before it goes
/// out; taken back in (and removed) once activity.json can be written again.
const HELD_FILE: &str = "activity.json.held";

fn join_notice(main: Option<String>, held: Option<&str>) -> Option<String> {
    match (main, held) {
        (Some(m), Some(h)) => Some(format!("{m} {h}")),
        (Some(m), None) => Some(m),
        (None, h) => h.map(str::to_string),
    }
}

/// The key that tells two copies of one line apart from two lines.
fn key(i: &Item) -> (String, Option<String>, u64, Option<u64>, u64) {
    match &i.id {
        Some(id) => (i.kind.clone(), Some(id.clone()), 0, None, 0),
        None => (i.kind.clone(), None, i.amount, i.height, i.time),
    }
}

impl Activity {
    fn entry(&mut self, me: &str, now: u64) -> &mut Totals {
        if !self.totals.contains_key(me) {
            while self.totals.len() >= TOTALS_MAX {
                evict_total(&mut self.totals, None);
            }
        }
        self.totals.entry(me.into()).or_insert_with(|| Totals { since: now, ..Totals::default() })
    }

    pub fn count(&mut self, me: &str, kind: &str, amount: u64, today: i64) {
        let slot = match kind {
            "mined" | "payout" => 0,
            "pool" => 1,
            "vault" => 2,
            _ => return,
        };
        if amount == 0 {
            return;
        }
        let Some(t) = self.totals.get_mut(me).filter(|t| t.at > 0) else { return };
        t.all[slot] = t.all[slot].saturating_add(amount);
        t.days.retain(|&day, _| day <= today);
        // Use the earliest day the money could have come.
        let day = t.days.entry(t.at.min(today)).or_default();
        day[slot] = day[slot].saturating_add(amount);
        while t.days.len() > TOTALS_MAX {
            t.days.pop_first();
        }
    }

    pub fn mining_debt(&self, me: &str) -> u64 {
        self.seen.as_ref().filter(|s| s.addr == me)
            .map_or(0, |s| s.owed.min(s.owed_mined).saturating_add(s.doubt))
    }

    pub fn looked(&mut self, me: &str, reset: bool, day: i64, now: u64) -> bool {
        let mut changed = false;
        if let Some(old) = self.seen.as_ref().map(|s| s.addr.as_str()).filter(|&old| old != me) {
            let debt = self.mining_debt(old);
            if debt > 0 {
                if let Some(t) = self.totals.get_mut(old) {
                    // The debt goes away with the last look.
                    for amounts in std::iter::once(&mut t.all).chain(t.days.values_mut()) {
                        changed |= amounts[0] > 0;
                        amounts[0] = amounts[0].saturating_sub(debt);
                    }
                }
            }
        }
        changed |= reset && self.totals.remove(me).is_some();
        changed |= !self.totals.contains_key(me);
        let t = self.entry(me, now);
        changed |= t.at != day;
        t.at = day;
        changed
    }

    pub fn totals_at(&self, me: &str, today: i64) -> Option<(u64, [[u64; 3]; 3])> {
        let t = self.totals.get(me)?;
        let mut week = [0u64; 3];
        for (_, amounts) in t.days.range(today.saturating_sub(6)..=today) {
            for (sum, &amount) in week.iter_mut().zip(amounts) {
                *sum = sum.saturating_add(amount);
            }
        }
        let mut totals = [t.days.get(&today).copied().unwrap_or_default(), week, t.all];
        let debt = self.mining_debt(me);
        for amounts in &mut totals {
            amounts[0] = amounts[0].saturating_sub(debt);
        }
        Some((t.since, totals))
    }

    pub fn merge_totals(&mut self, theirs: BTreeMap<String, Totals>) {
        let rank = |t: &Totals| (t.days.keys().next_back().copied(), t.all.into_iter().fold(0, u64::saturating_add));
        for (addr, other) in theirs {
            if let Some(kept) = self.totals.get_mut(&addr) {
                // A line can be under different days in the two copies.
                if rank(&other) > rank(kept) {
                    kept.days = other.days;
                }
                kept.since = kept.since.min(other.since);
                kept.at = kept.at.min(other.at);
                for (k, amount) in kept.all.iter_mut().zip(other.all) {
                    *k = (*k).max(amount);
                }
            } else {
                self.totals.insert(addr, other);
            }
        }
        let keep = self.seen.as_ref().map(|s| s.addr.as_str());
        while self.totals.len() > TOTALS_MAX {
            evict_total(&mut self.totals, keep);
        }
    }

    /// Mining and mining splits already listed up to `blocks` blocks back from `at`.
    pub fn mined_near(&self, at: u64, blocks: u64) -> u64 {
        let range = at.saturating_sub(blocks)..=at;
        self.items.iter()
            .filter(|x| matches!(x.kind.as_str(), "payout" | "mined") && x.height.is_some_and(|h| range.contains(&h)))
            .map(|x| x.amount)
            .fold(0, u64::saturating_add)
    }

    /// Never refuses: a damaged file is copied aside first (and a new list starts, or the readable lines are
    /// kept), a file that cannot be read is left alone, and either way the Activity tab says what happened.
    /// (The safety gap was found by SidGrip, community PR #74.)
    pub fn load(dir: &Path) -> Activity {
        let mut a = Activity::load_main(dir);
        // what a run kept while the file was on hold: newer than the file, so it wins where both have a line
        let held = dir.join(HELD_FILE);
        let what = match read_activity(&held) {
            Read::Missing => return a,
            Read::Items(items, seen, totals, bad) => {
                let older = std::mem::replace(&mut a.items, items);
                let older_seen = std::mem::replace(&mut a.seen, seen);
                let older_totals = std::mem::replace(&mut a.totals, totals);
                a.merge(older, older_seen);
                a.merge_totals(older_totals);
                if bad == 0 {
                    return a;
                }
                format!("{bad} lines of {HELD_FILE} could not be read and are left out")
            }
            Read::Unreadable(e) => {
                a.held_keep = true;
                a.set_held_note(Some(format!("The wallet could not read {HELD_FILE} ({e}) and keeps it as it is.")));
                return a;
            }
            Read::Damaged => format!("{HELD_FILE} was damaged and could not be used"),
        };
        let note = match copy_aside(&held) {
            Ok(name) => format!("{what}. The old file is saved beside it as {name}."),
            Err(e) => {
                a.held_keep = true;
                format!("{what}, and it could not be copied aside ({e}), so the wallet keeps it as it is.")
            }
        };
        a.set_held_note(Some(note));
        a
    }

    /// Sets (or clears) the sentence about activity.json.held, after the one about activity.json.
    fn set_held_note(&mut self, note: Option<String>) {
        let main = match (self.notice.take(), &self.held_note) {
            (Some(n), Some(h)) => match n.strip_suffix(h.as_str()) {
                Some(m) => Some(m.trim_end().to_string()).filter(|m| !m.is_empty()),
                None => Some(n),
            },
            (n, _) => n,
        };
        self.held_note = note.map(|n| format!("{n} {SAFE}"));
        self.notice = join_notice(main, self.held_note.as_deref());
    }

    fn load_main(dir: &Path) -> Activity {
        let path = dir.join("activity.json");
        match read_activity(&path) {
            Read::Missing => Activity::default(),
            Read::Items(items, seen, totals, 0) => Activity { items, seen, totals, ..Activity::default() },
            Read::Unreadable(e) => Activity {
                notice: Some(format!("The wallet could not read its activity list ({e}). Close other programs that may hold the file, such as an antivirus or a sync folder, then restart the wallet. Until then new activity is written to activity.json.held beside it. {SAFE}")),
                hold: true,
                ..Activity::default()
            },
            r => {
                let (items, seen, totals, what) = match r {
                    Read::Items(items, seen, totals, bad) => (items, seen, totals, format!("{bad} lines of the activity list could not be read and are left out")),
                    _ => (vec![], None, BTreeMap::new(), "The activity list was damaged and a new one was started".to_string()),
                };
                match copy_aside(&path) {
                    Ok(name) => Activity {
                        items,
                        seen,
                        totals,
                        notice: Some(format!("{what}. The old file is saved beside it as {name}. {SAFE}")),
                        ..Activity::default()
                    },
                    // never written over without a copy: the list lives in memory until a copy can be made
                    Err(e) => Activity {
                        items,
                        seen,
                        totals,
                        notice: Some(format!("{what}, and the old file could not be copied aside ({e}), so the wallet does not write over it. Restart the wallet once other programs let go of the folder. {SAFE}")),
                        hold: true,
                        ..Activity::default()
                    },
                }
            }
        }
    }

    /// An error only when nothing could be written at all (then a send is not posted: it must be written down
    /// before it goes out). While activity.json is on hold the list goes to activity.json.held instead.
    pub fn save(&mut self, dir: &Path) -> Result<(), String> {
        let saved = self.save_to_disk(dir);
        self.unsaved = saved.is_err();
        saved
    }

    fn save_to_disk(&mut self, dir: &Path) -> Result<(), String> {
        if self.held_keep {
            self.read_held_again(dir);
        }
        let held = self.hold && !self.retake(dir);
        // under what an older wallet reads back: the deepest sends in a block let go of their signed bytes first
        let mut raws: Vec<(u64, usize)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(k, x)| match (&x.status, &x.raw) {
                (Status::InBlock(h), Some(_)) => Some((*h, k)),
                _ => None,
            })
            .collect();
        raws.sort();
        let mut v = self.to_json();
        let mut size = pretty_len(&v);
        let mut next = raws.into_iter();
        while size > ACTIVITY_WRITE_MAX {
            let Some((_, k)) = next.next() else { break };
            size -= self.items[k].raw.take().map_or(0, |r| r.len());
            v = Value::Null;
        }
        if v.is_null() {
            v = self.to_json();
        }
        if held {
            return self.save_held(dir, |p| write(p, &v)); // activity.json stays as it is
        }
        write(&dir.join("activity.json"), &v)?;
        if self.held_keep {
            // activity.json has moved on past it: it must not win over the file at the next start
            if let Ok(name) = move_aside(&dir.join(HELD_FILE)) {
                self.held_is_aside(dir, &name);
            }
        } else {
            let _ = std::fs::remove_file(dir.join(HELD_FILE));
        }
        Ok(())
    }

    /// Writes a new held file with `put`. An old one that was kept is put aside first (if that fails, go on: a
    /// send is never refused over this), and comes back when the new one cannot be written (a full disk): the
    /// next start then still reads its good lines.
    fn save_held(&mut self, dir: &Path, put: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
        let path = dir.join(HELD_FILE);
        let aside = if self.held_keep { move_aside(&path).ok() } else { None };
        let r = put(&path);
        match aside {
            Some(name) if r.is_ok() || std::fs::rename(dir.join(&name), &path).is_err() => self.held_is_aside(dir, &name),
            None if r.is_ok() => self.held_keep = false, // this run's own list is there now, not an old file
            _ => {}
        }
        r
    }

    /// The kept held file is now `name`: says so, and lets the oldest copies go.
    fn held_is_aside(&mut self, dir: &Path, name: &str) {
        self.held_keep = false;
        self.set_held_note(Some(format!(
            "The wallet could not use all of {HELD_FILE}, so sends in it may be missing from this list. It is saved as {name}."
        )));
        let had: Vec<_> = copies(dir).into_iter().filter(|(_, f)| f != name).collect();
        prune_copies(dir, &had);
    }

    /// Another program may have let go of the kept held file since: what can be read now joins the list, as the
    /// older copy (this run has moved on). When all of it could be read there is nothing left to keep.
    fn read_held_again(&mut self, dir: &Path) {
        match read_activity(&dir.join(HELD_FILE)) {
            Read::Items(items, seen, totals, bad) => {
                self.merge(items, seen);
                self.merge_totals(totals);
                if bad > 0 {
                    return;
                }
            }
            Read::Missing => {}
            Read::Unreadable(_) | Read::Damaged => return,
        }
        self.held_keep = false;
        self.set_held_note(None);
    }

    /// The save with the new send `id` failed: the lines are again as before that send (`was`), and older ones that the
    /// save read back from the file stay.
    pub fn take_back(&mut self, was: Vec<Item>, id: &str) {
        let mut now = std::mem::replace(&mut self.items, was);
        now.retain(|x| x.id.as_deref() != Some(id));
        self.merge(now, None);
    }

    /// Lines from another copy of the list (`theirs`, older) joined with these: one line each, these first where
    /// both have it, in time order. The newer last look wins.
    fn merge(&mut self, theirs: Vec<Item>, mut seen: Option<Seen>) {
        let mine = std::mem::take(&mut self.items);
        let have: std::collections::HashSet<_> = mine.iter().map(key).collect();
        let mut all: Vec<Item> = theirs.into_iter().filter(|i| !have.contains(&key(i))).collect();
        all.extend(mine);
        all.sort_by_key(|i| i.time);
        for i in all {
            self.push(i);
        }
        if seen.as_ref().map(|s| s.height) > self.seen.as_ref().map(|s| s.height) {
            std::mem::swap(&mut self.seen, &mut seen);
        }
        if let (Some(kept), Some(other)) = (&mut self.seen, seen) {
            if kept.addr == other.addr {
                if kept.tip.is_empty() || kept.tip != other.tip {
                    kept.trail.clear();
                }
                let mined = kept.owed_mined.max(other.owed_mined);
                if other.owed > kept.owed {
                    (kept.owed, kept.owed_at, kept.owed_mined) = (other.owed, other.owed_at, other.owed_mined);
                }
                kept.owed_mined = mined.min(kept.owed);
                kept.doubt = kept.doubt.max(other.doubt);
            }
        }
    }

    fn to_json(&self) -> Value {
        let items: Vec<Value> = self
            .items
            .iter()
            .map(|i| {
                let mut m = json!({"kind": i.kind, "amount": i.amount.to_string(), "fee": i.fee.to_string(), "other": i.other,
                       "id": i.id, "nonce": i.nonce.map(|x| x.to_string()), "height": i.height.map(|x| x.to_string()),
                       "time": i.time.to_string(), "status": i.status.text(), "raw": i.raw});
                if let Some(check) = i.refusal_check {
                    m["refusal_check"] = json!({"until": check.until.to_string(), "position": check.position.to_string(), "closed": check.closed});
                }
                if !i.absorbed && i.absorbed_by_default(self.seen.as_ref()) {
                    m["absorbed"] = Value::Bool(false);
                }
                if let Some(tip) = i.offer_tip {
                    m["offer_tip"] = Value::String(tip.to_string());
                }
                if !i.send_intents.is_empty() {
                    m["send_intents"] = json!(i.send_intents);
                }
                if let Some(sender) = &i.faucet_sender {
                    m["faucet_sender"] = json!(sender);
                }
                if let Some(inv) = &i.faucet_invoice {
                    m["faucet_invoice"] = Value::String(inv.clone());
                }
                if let Some(exp) = i.faucet_invoice_expires_at {
                    m["faucet_invoice_expires_at"] = Value::String(exp.to_string());
                }
                m
            })
            .collect();
        let seen = self.seen.as_ref().map(|s| {
            let trail: Vec<_> = s.trail.iter().map(|m| json!({"height": m.height.to_string(), "id": m.id, "mining": m.mining.to_string()})).collect();
            let mut value = json!({"addr": s.addr, "balance": s.balance.to_string(), "nonce": s.nonce.to_string(), "height": s.height.to_string(),
                   "tip": s.tip, "trail": trail,
                   "owed": s.owed.to_string(), "owed_at": s.owed_at.to_string(), "owed_mined": s.owed_mined.to_string(), "doubt": s.doubt.to_string()});
            if s.pending_balance != PendingBalance::default() {
                value["pending_balance"] = json!({
                    "out": s.pending_balance.out.to_string(),
                    "nonce_delta": s.pending_balance.nonce_delta.to_string(),
                });
            }
            value
        });
        let totals: serde_json::Map<_, _> = self.totals.iter().map(|(addr, t)| {
            let days: serde_json::Map<_, _> = t.days.iter()
                .map(|(day, amounts)| (day.to_string(), json!(amounts.map(|n| n.to_string()))))
                .collect();
            (addr.clone(), json!({"since": t.since.to_string(), "at": t.at.to_string(),
                "all": t.all.map(|n| n.to_string()), "days": days}))
        }).collect();
        json!({"items": items, "seen": seen, "totals": totals})
    }

    /// While on hold: tries the file again. When it can be read (and, if damaged, copied aside), what it holds
    /// comes first, then what this run added in memory, and saving goes on as usual. True when saving may go on.
    fn retake(&mut self, dir: &Path) -> bool {
        let file = Activity::load_main(dir);
        if file.hold {
            return false;
        }
        self.merge(file.items, file.seen);
        self.merge_totals(file.totals);
        self.notice = join_notice(file.notice, self.held_note.as_deref());
        self.hold = false;
        true
    }

    /// Adds an item; past ACTIVITY_MAX the oldest settled items go. Payouts and other lines with no
    /// send's id (they come with nearly every block) have their own ACTIVITY_MAX, so they never push out
    /// a send or a receipt that has one. A send on its way is never dropped: it holds a nonce and the
    /// signed send that is offered again. Nor is a refused one that may still land.
    pub fn push(&mut self, i: Item) {
        self.items.push(i);
        let mut kept: usize = self
            .items
            .iter()
            .filter(|x| !x.status.is_pending())
            .filter_map(|x| x.raw.as_ref().map(String::len))
            .sum();
        for x in self.items.iter_mut().filter(|x| matches!(x.status, Status::InBlock(_))) {
            match &x.raw {
                Some(r) if kept > RAW_KEPT_MAX => {
                    kept -= r.len();
                    x.raw = None;
                }
                _ => {}
            }
        }
        for income in [true, false] {
            let of_it = |x: &Item| (x.kind != "sent" && x.id.is_none()) == income;
            let mut over = self.items.iter().filter(|x| of_it(x)).count().saturating_sub(ACTIVITY_MAX);
            if over > 0 {
                self.items.retain(|x| {
                    if over > 0 && of_it(x) && !x.status.is_pending() && !x.may_land() {
                        over -= 1;
                        false
                    } else {
                        true
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A send whose save fails takes only itself back: lines that the save read back from a file that was held stay.
    #[test]
    fn a_failed_send_keeps_the_lines_read_back_from_the_file() {
        let dir = std::env::temp_dir().join(format!("goose-take-back-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let line = |id: &str, raw: Option<&str>| Item {
            kind: "sent".into(),
            amount: 1,
            fee: 1,
            other: None,
            id: Some(id.into()),
            nonce: Some(0),
            height: None,
            time: 1,
            status: Status::Refused("E_TX_NONCE".into()),
            raw: raw.map(String::from),
            absorbed: false,
            send_intents: vec![],
            faucet_invoice: None,
            faucet_invoice_expires_at: None,
            faucet_sender: None,
            refusal_check: None,
            offer_tip: None,
        };
        // the file cannot be read (a folder stands in its place) while the wallet starts
        std::fs::create_dir_all(dir.join("activity.json")).unwrap();
        let mut a = Activity::load(&dir);
        a.push(line("this run", Some("aa")));
        std::fs::remove_dir(dir.join("activity.json")).unwrap();
        let mut older = Activity::default();
        older.push(line("older", None));
        older.save(&dir).unwrap();
        // the send: the refused line lets its bytes go, the new line comes, and the save reads the file again
        let was = a.items.clone();
        a.items[0].raw = None;
        a.push(line("new", None));
        a.save(&dir).unwrap();
        a.take_back(was, "new");
        let mut left: Vec<_> = a.items.iter().map(|x| (x.id.as_deref().unwrap(), x.raw.as_deref())).collect();
        left.sort();
        assert_eq!(left, [("older", None), ("this run", Some("aa"))]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Use these settings" was cut off between putting the old file aside and writing the new one: the next start waits
    /// for the person again, and never goes online as a new wallet.
    #[test]
    fn settings_that_went_with_only_an_old_copy_left_are_unread() {
        let dir = std::env::temp_dir().join(format!("goose-settings-went-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json.damaged-7"), "{").unwrap();
        assert!(Settings::load(&dir).unread.is_none(), "no wallet here yet");
        std::fs::write(dir.join("wallet.key"), "").unwrap();
        let mut s = Settings::load(&dir);
        assert!(s.unread.is_some() && !s.start_mining);
        s.take_over(&dir).unwrap();
        assert!(Settings::load(&dir).unread.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #158: the mark of a running wallet and the wait after a crash are kept as saved, and a file from before
    /// they existed reads as a quit with nothing waiting.
    #[test]
    fn a_settings_file_without_the_running_mark_reads_as_a_quit() {
        let dir = std::env::temp_dir().join(format!("goose-store-running-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!Settings::load(&dir).running, "no settings file");
        std::fs::write(dir.join("settings.json"), r#"{"threads": 2, "gpu_on": true}"#).unwrap();
        let mut s = Settings::load(&dir);
        assert!(!s.running && !s.mining_waits, "a file from an earlier version");
        (s.running, s.mining_waits) = (true, true);
        s.save(&dir).unwrap();
        let s = Settings::load(&dir);
        assert!(s.running && s.mining_waits);
        std::fs::write(dir.join("settings.json"), r#"{"running": "yes", "mining_waits": 1}"#).unwrap();
        let s = Settings::load(&dir);
        assert!(!s.running && !s.mining_waits, "only true is a mark");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Open and mine by itself each time the wallet starts" and the marks beside it are kept as saved. A file from
    /// before they existed has them off, and only a real `true` turns them on.
    #[test]
    fn an_old_settings_file_has_the_open_by_itself_switch_off() {
        let dir = std::env::temp_dir().join(format!("goose-store-open-alone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!Settings::load(&dir).open_alone, "no settings file");
        std::fs::write(dir.join("settings.json"), r#"{"threads": 2, "start_mining": true}"#).unwrap();
        let mut s = Settings::load(&dir);
        assert!(s.start_mining && !s.open_alone && !s.on_trial, "a file from an earlier version");
        (s.open_alone, s.on_trial) = (true, true);
        s.save(&dir).unwrap();
        let s = Settings::load(&dir);
        assert!(s.open_alone && s.on_trial);
        for not_true in ["1", r#""true""#, "null"] {
            std::fs::write(dir.join("settings.json"), format!(r#"{{"open_alone": {not_true}}}"#)).unwrap();
            assert!(!Settings::load(&dir).open_alone, "{not_true}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_wallet_does_not_start_mining_by_itself() {
        let dir = std::env::temp_dir().join(format!("goose-store-mining-default-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!Settings::load(&dir).start_mining, "no settings file: mining stays off");
        // a settings file from before this setting existed keeps what it had
        std::fs::write(dir.join("settings.json"), r#"{"threads": 2}"#).unwrap();
        assert!(Settings::load(&dir).start_mining);
        std::fs::write(dir.join("settings.json"), r#"{"start_mining": false}"#).unwrap();
        assert!(!Settings::load(&dir).start_mining);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_no_wallet_uses_are_dropped_by_a_save_not_by_a_load() {
        let dir = std::env::temp_dir().join(format!("goose-store-old-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = r#"{"threads": 3, "tuned": {"threads": 2}, "tune_tries": 1}"#;
        std::fs::write(dir.join("settings.json"), old).unwrap();
        let s = Settings::load(&dir);
        assert_eq!(s.threads, 3);
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), old, "a load writes nothing");
        s.save(&dir).unwrap();
        let v: Value = serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap();
        assert!(v.get("tuned").is_none() && v.get("tune_tries").is_none(), "{v}");
        assert_eq!(v["threads"], 3, "the rest is kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_last_seen_balance_is_kept_on_disk() {
        let dir = std::env::temp_dir().join(format!("goose-store-seen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Activity::load(&dir).seen, None);
        let mut seen = Seen { addr: "goose1x".into(), balance: 7, nonce: 2, height: 9, owed: 5, owed_at: 8, owed_mined: 3, doubt: 1, tip: "aa".repeat(32), trail: vec![], ..Seen::default() };
        seen.pending_balance = PendingBalance { out: -4, nonce_delta: -1 };
        seen.mark(9, Some(&"aa".repeat(32)), 3);
        let mut a = Activity { seen: Some(seen.clone()), ..Activity::default() };
        a.save(&dir).unwrap();
        assert_eq!(Activity::load(&dir).seen, a.seen);
        a.merge(vec![], None);
        a.merge(vec![], Some(seen.clone()));
        assert_eq!(a.seen, Some(seen.clone()));
        let mark = a.to_json()["seen"]["trail"][0].clone();
        assert!(trail_of(&json!([mark, mark])).is_none());
        assert!(trail_of(&json!([{"id": "bad", "height": "9", "mining": "3"}])).is_none());
        std::fs::write(dir.join("activity.json"), r#"{"items":[],"seen":{"addr":"goose1x","balance":"7","nonce":"2","height":"9","owed":"-1","owed_mined":3}}"#).unwrap();
        assert_eq!(Activity::load(&dir).seen, Some(Seen { addr: seen.addr.clone(), balance: 7, nonce: 2, height: 9, ..Seen::default() }));
        let newer = Seen { balance: 6, height: 10, owed: 2, owed_at: 10, owed_mined: 1, doubt: 4, tip: "bb".repeat(32), ..seen.clone() };
        for (mine, other) in [(seen.clone(), newer.clone()), (newer.clone(), seen)] {
            a.seen = Some(mine);
            a.merge(vec![], Some(other));
            assert_eq!(a.seen, Some(Seen { owed: 5, owed_at: 8, owed_mined: 3, trail: vec![], ..newer.clone() }));
        }
        // an activity file from before this existed loads with nothing seen
        std::fs::write(dir.join("activity.json"), r#"{"items": []}"#).unwrap();
        assert_eq!(Activity::load(&dir).seen, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn payout_lines_never_push_out_a_send() {
        let item = |kind: &str, id: Option<&str>, n: u64| Item {
            kind: kind.into(),
            amount: n,
            fee: 0,
            other: None,
            id: id.map(str::to_string),
            nonce: None,
            height: Some(n),
            time: n,
            status: Status::InBlock(n),
            raw: None,
            absorbed: false,
            send_intents: vec![],
            faucet_invoice: None,
            faucet_invoice_expires_at: None,
            faucet_sender: None,
            refusal_check: None,
            offer_tip: None,
        };
        let mut a = Activity::default();
        a.push(item("sent", Some("a"), 1));
        for n in 0..(ACTIVITY_MAX as u64 * 3) {
            a.push(item(if n % 2 == 0 { "pool" } else { "vault" }, None, n + 2));
        }
        let mut b = Activity::default();
        b.push(Item { status: Status::Refused("E_TX_FEE".into()), raw: Some("ab".into()), ..item("sent", Some("a"), 1) });
        for n in 0..(ACTIVITY_MAX as u64 * 2) {
            b.push(item("received", Some("b"), n + 2));
        }
        assert_eq!((b.items.len(), b.items[0].may_land()), (ACTIVITY_MAX, true), "receipts do not push it out");
        assert_eq!(a.items.len(), ACTIVITY_MAX + 1);
        assert_eq!(a.items[0].kind, "sent", "the send is still there");
        assert_eq!(a.items.last().unwrap().height, Some(ACTIVITY_MAX as u64 * 3 + 1), "the newest payouts stay");
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("goose-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sent(id: &str, status: Status, raw: Option<String>) -> Item {
        Item { kind: "sent".into(), amount: 5, fee: 1, other: None, id: Some(id.into()), nonce: Some(1), height: None,
               time: 9, status, raw, absorbed: false, send_intents: vec![], faucet_invoice: None, faucet_invoice_expires_at: None,
               refusal_check: None, offer_tip: None, faucet_sender: None }
    }

    fn damaged(dir: &std::path::Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|f| f.starts_with("activity.json.damaged-"))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn many_later_sends_do_not_push_out_the_bytes_of_a_refused_one() {
        let mut a = Activity::default();
        let big = || Some("a".repeat(RAW_KEPT_MAX / 10));
        a.push(sent("00", Status::Refused("E_TX_FEE".into()), big()));
        for i in 1..20 {
            a.push(sent(&i.to_string(), Status::InBlock(i), big()));
        }
        assert!(a.items[0].may_land());
        assert!(a.items[1].raw.is_none() && a.items[19].raw.is_some(), "the oldest settled ones go");
    }

    #[test]
    fn a_damaged_activity_file_is_copied_aside_and_sending_goes_on() {
        let dir = tmp("damaged");
        std::fs::write(dir.join("activity.json"), b"{\"items\": [ this is not json").unwrap();
        let mut a = Activity::load(&dir);
        assert!(a.items.is_empty());
        let note = a.notice.clone().unwrap();
        assert!(note.contains("damaged") && note.contains("GOOSE is safe"), "{note}");
        let copies = damaged(&dir);
        assert_eq!(copies.len(), 1);
        assert_eq!(std::fs::read(dir.join(&copies[0])).unwrap(), b"{\"items\": [ this is not json", "the copy is the old file");
        assert!(note.contains(&copies[0]), "the notice names the copy");
        // a send is saved as usual
        a.push(sent("aa", Status::OnItsWay, Some("ab".into())));
        a.save(&dir).unwrap();
        let b = Activity::load(&dir);
        assert_eq!(b.items.len(), 1);
        assert!(b.notice.is_none(), "the new file is fine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lines_that_cannot_be_read_are_left_out_after_a_copy() {
        let dir = tmp("bad-lines");
        std::fs::write(
            dir.join("activity.json"),
            br#"{"items": [{"kind": "sent", "amount": "5", "id": "aa"}, {"kind": "sent", "amount": 5}, {"amount": "1"}]}"#,
        )
        .unwrap();
        let a = Activity::load(&dir);
        assert_eq!(a.items.len(), 1);
        assert!(a.notice.as_deref().unwrap().starts_with("2 lines"), "{:?}", a.notice);
        assert_eq!(damaged(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_the_wallet_cannot_read_is_never_written_over() {
        let dir = tmp("unreadable");
        // a folder where the file should be: reading it fails, as a file another program holds does
        std::fs::create_dir_all(dir.join("activity.json")).unwrap();
        std::fs::write(dir.join("activity.json").join("keep"), b"x").unwrap();
        let mut a = Activity::load(&dir);
        assert!(a.notice.as_deref().unwrap().contains("could not read"), "{:?}", a.notice);
        a.push(sent("aa", Status::OnItsWay, Some("ab".into())));
        assert_eq!(a.save(&dir), Ok(()), "a save never fails a send");
        assert!(dir.join("activity.json").join("keep").exists(), "nothing written over it");
        assert_eq!(a.items.len(), 1, "kept in memory");
        // written down beside it: a wallet started now (after a crash) still has the send and its signed bytes
        let crash = Activity::load(&dir);
        assert!(crash.hold && crash.items.len() == 1 && crash.items[0].raw.is_some());
        // the other program lets go: the next save takes the file's list, then what this run added
        std::fs::remove_dir_all(dir.join("activity.json")).unwrap();
        let mut old = Activity::default();
        old.push(sent("00", Status::InBlock(3), None));
        old.save(&dir).unwrap();
        a.save(&dir).unwrap();
        assert!(a.notice.is_none());
        let ids: Vec<_> = Activity::load(&dir).items.into_iter().filter_map(|x| x.id).collect();
        assert_eq!(ids, ["00", "aa"]);
        assert!(!dir.join(HELD_FILE).exists(), "taken back in");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_held_file_is_kept_when_the_main_file_is_fine() {
        let dir = tmp("held-damaged");
        let mut good = Activity::default();
        good.push(sent("00", Status::InBlock(3), None));
        good.save(&dir).unwrap();
        let bad = b"{\"items\": [ this is not json";
        std::fs::write(dir.join(HELD_FILE), bad).unwrap();
        let mut a = Activity::load(&dir);
        assert_eq!(a.items.len(), 1, "the main file's list is used");
        let note = a.notice.clone().unwrap();
        let copies = damaged(&dir);
        assert_eq!(copies.len(), 1, "{copies:?}");
        assert!(note.contains(&copies[0]) && note.contains("GOOSE is safe"), "{note}");
        a.save(&dir).unwrap();
        assert_eq!(std::fs::read(dir.join(&copies[0])).unwrap(), bad, "a copy with the same bytes is still there");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_good_lines_of_a_held_file_are_used_and_the_original_is_kept() {
        let dir = tmp("held-lines");
        let held = br#"{"items": [{"kind": "sent", "amount": "5", "id": "aa", "status": "on its way", "time": "9"}, {"amount": "1"}]}"#;
        std::fs::write(dir.join(HELD_FILE), held).unwrap();
        let mut a = Activity::load(&dir);
        assert_eq!(a.items.len(), 1);
        assert_eq!(a.items[0].id.as_deref(), Some("aa"), "the good line is in the list");
        assert!(a.notice.as_deref().unwrap().contains("1 line"), "{:?}", a.notice);
        a.save(&dir).unwrap();
        assert_eq!(Activity::load(&dir).items.len(), 1);
        let copies = damaged(&dir);
        assert_eq!(copies.len(), 1);
        assert_eq!(std::fs::read(dir.join(&copies[0])).unwrap(), held.to_vec(), "the original is kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file that cannot be read but can still be renamed (another program has it open, or no read permission).
    /// None when this system lets the test read it anyway (a Linux root user).
    #[allow(dead_code)]
    struct Lock(#[cfg(windows)] std::fs::File);

    fn lock(path: &std::path::Path) -> Option<Lock> {
        #[cfg(windows)]
        let l = {
            use std::os::windows::fs::OpenOptionsExt;
            // open for reading, sharing only delete (and so rename): nobody else may read it
            Lock(std::fs::OpenOptions::new().read(true).share_mode(4).open(path).unwrap())
        };
        #[cfg(unix)]
        let l = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
            Lock()
        };
        if std::fs::read(path).is_ok() {
            unlock(l, path.parent().unwrap());
            return None;
        }
        Some(l)
    }

    /// Lets go, and makes every activity file in the folder readable again (a locked file may have been renamed).
    fn unlock(l: Lock, dir: &std::path::Path) {
        #[cfg(windows)]
        drop(l);
        #[cfg(not(windows))]
        let _ = l; // nothing to let go of here: the permissions below are the lock
        #[cfg(unix)]
        for e in std::fs::read_dir(dir).unwrap().filter_map(Result::ok) {
            use std::os::unix::fs::PermissionsExt;
            if e.file_type().is_ok_and(|t| t.is_file()) {
                let _ = std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o600));
            }
        }
        #[cfg(not(unix))]
        let _ = dir;
    }

    #[test]
    fn a_held_file_that_cannot_be_read_is_not_lost_and_does_not_win_at_the_next_start() {
        let dir = tmp("held-unreadable");
        // the same send, on its way, in both files
        let mut f = Activity::default();
        f.push(sent("bb", Status::OnItsWay, Some("ab".into())));
        f.save(&dir).unwrap();
        let old = std::fs::read(dir.join("activity.json")).unwrap();
        std::fs::write(dir.join(HELD_FILE), &old).unwrap();
        let Some(l) = lock(&dir.join(HELD_FILE)) else { return };
        let mut a = Activity::load(&dir);
        assert!(a.notice.as_deref().unwrap().contains(HELD_FILE), "{:?}", a.notice);
        // the node refuses it; the person is told so
        a.items[0].status = Status::Refused("E_TX_FUNDS".into());
        a.items[0].raw = None;
        assert_eq!(a.save(&dir), Ok(()), "a save never fails a send");
        unlock(l, &dir);
        assert!(!dir.join(HELD_FILE).exists(), "it no longer sits where the next start reads it");
        let copies = damaged(&dir);
        assert_eq!(copies.len(), 1, "{copies:?}");
        assert_eq!(std::fs::read(dir.join(&copies[0])).unwrap(), old, "and it is kept");
        assert!(a.notice.as_deref().unwrap().contains(&copies[0]), "{:?}", a.notice);
        let b = Activity::load(&dir);
        assert_eq!(b.items[0].status, Status::Refused("E_TX_FUNDS".into()), "the refusal stands after a restart");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_held_file_is_not_written_over_while_the_main_file_is_on_hold_too() {
        let dir = tmp("held-both");
        // activity.json cannot be read (a folder stands in), and nor can the old held file
        std::fs::create_dir_all(dir.join("activity.json")).unwrap();
        let mut f = Activity::default();
        f.push(sent("old", Status::OnItsWay, Some("ab".into())));
        std::fs::write(dir.join(HELD_FILE), serde_json::to_string_pretty(&f.to_json()).unwrap()).unwrap();
        let old = std::fs::read(dir.join(HELD_FILE)).unwrap();
        let Some(l) = lock(&dir.join(HELD_FILE)) else { return };
        let mut a = Activity::load(&dir);
        assert!(a.hold && a.held_keep);
        a.push(sent("aa", Status::OnItsWay, Some("cd".into())));
        assert_eq!(a.save(&dir), Ok(()), "a save never fails a send");
        unlock(l, &dir);
        let copies = damaged(&dir);
        assert_eq!(copies.len(), 1, "the old file is not gone: {copies:?}");
        assert_eq!(std::fs::read(dir.join(&copies[0])).unwrap(), old);
        let ids: Vec<_> = Activity::load(&dir).items.into_iter().filter_map(|x| x.id).collect();
        assert_eq!(ids, ["aa"], "the new list is in the held file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_file_that_was_only_locked_at_the_start_is_read_before_the_save() {
        let dir = tmp("held-unlocked");
        let mut f = Activity::default();
        f.push(sent("main", Status::InBlock(3), None));
        f.save(&dir).unwrap();
        // a send only the held file has
        let mut h = Activity::default();
        h.push(sent("held", Status::OnItsWay, Some("ab".into())));
        write(&dir.join(HELD_FILE), &h.to_json()).unwrap();
        let ids = |a: &Activity| a.items.iter().filter_map(|x| x.id.clone()).collect::<Vec<_>>();
        let Some(l) = lock(&dir.join(HELD_FILE)) else { return };
        let mut a = Activity::load(&dir);
        unlock(l, &dir);
        assert_eq!(ids(&a), ["main"]);
        a.save(&dir).unwrap();
        assert!(ids(&a).contains(&"held".to_string()), "the send is back in the list: {:?}", ids(&a));
        assert!(!dir.join(HELD_FILE).exists() && damaged(&dir).is_empty(), "nothing in it is left to keep");
        assert!(a.notice.is_none(), "{:?}", a.notice);
        assert_eq!(ids(&Activity::load(&dir)).len(), 2, "and written down");
        // the same with a line that cannot be read: the good line is used, the file is kept
        let bad = br#"{"items": [{"kind": "sent", "amount": "5", "id": "more", "status": "on its way", "time": "9"}, {"amount": "1"}]}"#;
        std::fs::write(dir.join(HELD_FILE), bad).unwrap();
        let l = lock(&dir.join(HELD_FILE)).unwrap();
        let mut a = Activity::load(&dir);
        unlock(l, &dir);
        a.save(&dir).unwrap();
        assert!(ids(&Activity::load(&dir)).contains(&"more".to_string()));
        let copies = damaged(&dir);
        assert_eq!(copies.len(), 1, "{copies:?}");
        assert_eq!(std::fs::read(dir.join(&copies[0])).unwrap(), bad);
        assert!(a.notice.as_deref().unwrap().contains(&copies[0]), "{:?}", a.notice);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_file_put_aside_comes_back_when_the_new_one_cannot_be_written() {
        let dir = tmp("held-disk-full");
        for k in 0..DAMAGED_KEPT {
            std::fs::write(dir.join(format!("activity.json.damaged-{k}")), b"earlier").unwrap();
        }
        let old = br#"{"items": [{"kind": "sent", "amount": "5", "id": "aa", "status": "on its way", "time": "9"}, {"amount": "1"}]}"#;
        std::fs::write(dir.join(HELD_FILE), old).unwrap();
        // as after a start on a full disk: the held file is damaged and could not be copied
        let mut a = Activity { hold: true, held_keep: true, ..Activity::default() };
        a.set_held_note(Some(format!("{HELD_FILE} was damaged.")));
        let (note, before) = (a.notice.clone(), damaged(&dir));
        assert_eq!(a.save_held(&dir, |_| Err("disk full".into())), Err("disk full".into()));
        assert_eq!(std::fs::read(dir.join(HELD_FILE)).ok().as_deref(), Some(&old[..]), "the next start reads it as before");
        assert!(a.held_keep, "and it is still not written over");
        assert_eq!((a.notice.clone(), damaged(&dir)), (note, before), "nothing else changed");
        // there is room again
        assert_eq!(a.save_held(&dir, |p| std::fs::write(p, b"new").map_err(|e| e.to_string())), Ok(()));
        assert_eq!(std::fs::read(dir.join(HELD_FILE)).unwrap(), b"new");
        assert!(!a.held_keep);
        let left = damaged(&dir);
        assert_eq!(left.len(), DAMAGED_KEPT, "{left:?}");
        let name = left.iter().find(|f| std::fs::read(dir.join(f)).unwrap() == old).expect("the old file is kept");
        assert!(a.notice.as_deref().unwrap().contains(name.as_str()), "{:?}", a.notice);
        // no rename, but the write goes through (a lock that ends between the two): what is there now is this
        // run's own list, which must not be read back in as an old one (a send taken out since would return)
        std::fs::remove_file(dir.join(HELD_FILE)).unwrap();
        a.held_keep = true;
        assert_eq!(a.save_held(&dir, |p| std::fs::write(p, b"own").map_err(|e| e.to_string())), Ok(()));
        assert!(!a.held_keep);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_file_put_aside_counts_as_the_newest_copy() {
        let dir = tmp("held-newest");
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::create_dir_all(dir.join("activity.json")).unwrap(); // on hold
        std::fs::write(dir.join(HELD_FILE), b"the old list").unwrap();
        // written long before the other copies; a rename keeps that time
        std::fs::File::options().write(true).open(dir.join(HELD_FILE)).unwrap().set_modified(t).unwrap();
        for k in 1..DAMAGED_KEPT {
            std::fs::write(dir.join(format!("activity.json.damaged-{k}")), b"earlier").unwrap();
        }
        let mut a = Activity { hold: true, held_keep: true, ..Activity::default() };
        a.save(&dir).unwrap();
        std::fs::remove_dir_all(dir.join("activity.json")).unwrap();
        std::fs::write(dir.join("activity.json"), b"damaged").unwrap();
        let _ = Activity::load(&dir); // one more copy: the oldest goes
        let left = damaged(&dir);
        assert_eq!(left.len(), DAMAGED_KEPT);
        assert!(left.iter().any(|f| std::fs::read(dir.join(f)).unwrap() == b"the old list"), "{left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_file_that_is_a_folder_is_not_deleted_by_a_save() {
        let dir = tmp("held-folder");
        std::fs::create_dir_all(dir.join(HELD_FILE)).unwrap();
        std::fs::write(dir.join(HELD_FILE).join("keep"), b"x").unwrap();
        let mut a = Activity::load(&dir);
        a.push(sent("aa", Status::OnItsWay, Some("ab".into())));
        assert_eq!(a.save(&dir), Ok(()));
        assert!(dir.join("activity.json").exists(), "the main file is written");
        let copies = damaged(&dir);
        assert_eq!(copies.len(), 1);
        assert!(dir.join(&copies[0]).join("keep").exists(), "what was there is kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_the_notice_says_about_the_held_file_survives_taking_the_main_file_back() {
        let dir = tmp("held-notice");
        std::fs::create_dir_all(dir.join("activity.json")).unwrap(); // on hold
        std::fs::write(dir.join(HELD_FILE), br#"{"items": [{"kind": "sent", "amount": "5", "id": "aa", "time": "9"}, {"amount": "1"}]}"#).unwrap();
        let mut a = Activity::load(&dir);
        let copies = damaged(&dir);
        assert_eq!(copies.len(), 1);
        assert!(a.notice.as_deref().unwrap().contains(&copies[0]), "{:?}", a.notice);
        std::fs::remove_dir_all(dir.join("activity.json")).unwrap(); // the other program lets go
        a.save(&dir).unwrap();
        let note = a.notice.clone().unwrap();
        assert!(note.contains(&copies[0]) && !note.contains("could not read its activity list"), "{note}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_file_stays_small_enough_for_an_older_wallet() {
        let dir = tmp("size");
        let mut a = Activity::default();
        let raw = "ab".repeat(8_000);
        // more signed bytes than an older wallet reads back (1 MiB): sends on their way keep theirs
        for k in 0..40 {
            a.items.push(sent(&format!("p{k}"), Status::OnItsWay, Some(raw.clone())));
        }
        for k in 0..40u64 {
            a.items.push(sent(&format!("b{k}"), Status::InBlock(100 + k), Some(raw.clone())));
        }
        a.save(&dir).unwrap();
        let len = std::fs::metadata(dir.join("activity.json")).unwrap().len();
        assert!(len <= 1 << 20, "{len}");
        let b = Activity::load(&dir);
        assert!(b.items.iter().filter(|x| x.status.is_pending()).all(|x| x.raw.is_some()), "pending sends keep theirs");
        let kept: Vec<u64> = b
            .items
            .iter()
            .filter_map(|x| match (&x.status, &x.raw) {
                (Status::InBlock(h), Some(_)) => Some(*h),
                _ => None,
            })
            .collect();
        assert!(!kept.is_empty() && kept.len() < 40);
        assert!(kept.iter().all(|&h| h > 100 + 40 - kept.len() as u64 - 1), "the deepest went first: {kept:?}");
        // and a larger file (written by hand) is still read back
        let big = format!("{{\"items\": [{{\"kind\": \"sent\", \"amount\": \"5\", \"id\": \"x\", \"pad\": \"{}\"}}]}}", "0".repeat(2 << 20));
        std::fs::write(dir.join("activity.json"), big).unwrap();
        let c = Activity::load(&dir);
        assert_eq!((c.items.len(), c.notice.is_none()), (1, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copies_written_at_the_same_time_go_by_their_numbers() {
        let dir = tmp("same-time");
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        for n in ["activity.json.damaged-9", "activity.json.damaged-9-1", "activity.json.damaged-9-10", "activity.json.damaged-9-2"] {
            let f = std::fs::File::create(dir.join(n)).unwrap();
            f.set_modified(t).unwrap(); // as Windows can give files written in one moment
        }
        let order: Vec<String> = copies(&dir).into_iter().map(|(_, f)| f).collect();
        assert_eq!(order, ["activity.json.damaged-9-10", "activity.json.damaged-9-2", "activity.json.damaged-9-1", "activity.json.damaged-9"]);
        let _ = std::fs::remove_dir_all(&dir);
        // many damaged files in one moment (the Windows CI failure): a pruned copy's name is never used again,
        // so the newest copy stays first and a second start copies nothing
        let dir = tmp("same-time-prune");
        for k in 0..(DAMAGED_KEPT + 4) {
            std::fs::write(dir.join("activity.json"), format!("nonsense {k}")).unwrap();
            let _ = Activity::load(&dir);
            for f in damaged(&dir) {
                std::fs::File::options().write(true).open(dir.join(f)).unwrap().set_modified(t).unwrap();
            }
        }
        let left = damaged(&dir);
        assert_eq!(left.len(), DAMAGED_KEPT);
        let _ = Activity::load(&dir);
        assert_eq!(damaged(&dir), left, "the same damaged file is not copied again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_newest_copies_of_a_damaged_file_are_kept() {
        let dir = tmp("copies");
        let mut names = vec![];
        for k in 0..(DAMAGED_KEPT + 3) {
            std::fs::write(dir.join("activity.json"), format!("nonsense {k}")).unwrap();
            let a = Activity::load(&dir);
            names.push(a.notice.unwrap());
        }
        let left = damaged(&dir);
        assert_eq!(left.len(), DAMAGED_KEPT);
        // the copy the last notice names is one of them, and holds the last damaged file
        let named = names.last().unwrap().split(" as ").nth(1).unwrap().split(". ").next().unwrap().to_string();
        let last = left.iter().find(|f| **f == named).expect("the newest copy stays");
        assert_eq!(std::fs::read(dir.join(last)).unwrap(), format!("nonsense {}", DAMAGED_KEPT + 2).into_bytes());
        // the same damaged file seen again (a second start) is not copied again
        let _ = Activity::load(&dir);
        assert_eq!(damaged(&dir), left);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_from_wallet_1_0_0_loads_without_a_notice() {
        let dir = tmp("old");
        std::fs::write(
            dir.join("activity.json"),
            br#"{"items": [{"kind": "sent", "amount": "500", "fee": "1", "other": "goose1x", "id": "ab", "nonce": "3", "height": "7", "time": "9", "status": "in block 7", "raw": "abcd"}], "seen": {"addr": "goose1x", "balance": "2", "nonce": "3", "height": "7"}}"#,
        )
        .unwrap();
        let a = Activity::load(&dir);
        assert_eq!(a.items.len(), 1);
        assert!(a.notice.is_none() && a.seen.is_some() && damaged(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_list_on_hold_that_kept_the_files_lines_does_not_double_them() {
        let dir = tmp("no-doubles");
        let mut f = Activity::default();
        f.push(sent("aa", Status::OnItsWay, Some("ab".into())));
        f.push(sent("bb", Status::InBlock(4), None));
        f.save(&dir).unwrap();
        // as after a copy that failed: the file's lines in memory, on hold, and one of them moved on since
        let mut a = Activity::load(&dir);
        a.hold = true;
        a.items[0].status = Status::InBlock(5);
        a.push(sent("cc", Status::OnItsWay, Some("cd".into())));
        a.save(&dir).unwrap();
        let b = Activity::load(&dir);
        let ids: Vec<_> = b.items.iter().filter_map(|x| x.id.clone()).collect();
        assert_eq!(ids, ["aa", "bb", "cc"], "one line each");
        assert_eq!(b.items[0].status, Status::InBlock(5), "the newer copy of a line wins");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- saved mining totals ----

    fn line_of(kind: &str, amount: u64, n: u64) -> Item {
        Item {
            kind: kind.into(), amount, fee: 0, other: None, id: None, nonce: None, height: Some(n), time: n,
            status: Status::InBlock(n), raw: None, absorbed: false, send_intents: vec![], faucet_invoice: None, faucet_invoice_expires_at: None,
            refusal_check: None,
            offer_tip: None,
            faucet_sender: None,
        }
    }

    /// Today, week and all, after a look on `day`.
    fn shown(a: &Activity, me: &str, day: i64) -> [[u64; 3]; 3] {
        a.totals_at(me, day).unwrap().1
    }

    #[test]
    fn totals_hold_more_than_the_list_and_are_kept_on_disk() {
        let dir = tmp("totals-300");
        let mut a = Activity::default();
        assert_eq!(a.totals_at("me", 100), None);
        assert!(a.looked("me", false, 100, 7), "a new entry is saved");
        assert!(!a.looked("me", false, 100, 8), "nothing new the same day");
        for n in 0..300 {
            a.push(line_of("payout", 2, n));
            a.count("me", "payout", 2, 100);
        }
        for (kind, amount) in [("mined", 5), ("pool", 3), ("vault", 1), ("received", 50), ("closed", 50), ("sent", 50)] {
            a.count("me", kind, amount, 100);
        }
        assert_eq!(a.items.len(), ACTIVITY_MAX);
        assert_eq!(shown(&a, "me", 100), [[605, 3, 1]; 3]);
        a.save(&dir).unwrap();
        let b = Activity::load(&dir);
        assert_eq!(b.totals, a.totals);
        assert_eq!((b.totals_at("me", 100).unwrap().0, shown(&b, "me", 100)), (7, [[605, 3, 1]; 3]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn totals_go_by_address_and_by_day() {
        let mut a = Activity::default();
        a.looked("me", false, 100, 1);
        a.count("me", "mined", 5, 100);
        a.looked("other", false, 100, 2);
        a.count("other", "payout", 9, 100);
        assert_eq!(shown(&a, "me", 100)[2], [5, 0, 0]);
        assert_eq!(shown(&a, "other", 100)[2], [9, 0, 0]);
        // the next day
        assert!(a.looked("me", false, 101, 3));
        a.count("me", "payout", 7, 101);
        assert_eq!(shown(&a, "me", 101).map(|t| t[0]), [7, 12, 12]);
        // a week later the first day has left the week
        assert_eq!(shown(&a, "me", 106).map(|t| t[0]), [0, 12, 12]);
        assert_eq!(shown(&a, "me", 107).map(|t| t[0]), [0, 7, 12]);
        // a line written after a gap counts for the day the gap began, not for today
        a.count("me", "payout", 11, 104);
        assert_eq!(shown(&a, "me", 104).map(|t| t[0]), [0, 23, 23]);
        a.looked("me", false, 104, 4);
        a.count("me", "payout", 1, 104);
        assert_eq!(shown(&a, "me", 104).map(|t| t[0]), [1, 24, 24]);
        // the clock goes back: the later days are dropped, "all" keeps them
        a.count("me", "mined", 2, 100);
        assert_eq!(shown(&a, "me", 100).map(|t| t[0]), [7, 7, 26]);
        assert_eq!(a.totals["me"].days.keys().copied().collect::<Vec<_>>(), [100]);
        // no look yet, or one at an old block: the money may be older than the start, so it is not counted
        let mut b = Activity::default();
        b.count("me", "mined", 5, 100);
        assert_eq!(b.totals_at("me", 100), None);
        b.looked("me", false, 0, 1);
        b.count("me", "mined", 5, 100);
        assert_eq!(shown(&b, "me", 100), [[0; 3]; 3]);
        assert!(b.looked("me", false, 100, 2));
        b.count("me", "mined", 5, 100);
        assert_eq!(shown(&b, "me", 100), [[5, 0, 0]; 3]);
    }

    #[test]
    fn totals_keep_eight_days_and_eight_addresses_and_never_overflow() {
        let dir = tmp("totals-full");
        let mut a = Activity::default();
        for n in 0..20u64 {
            let me = format!("goose1{n:058}");
            a.looked(&me, false, 100 + n as i64, n);
            for d in 0..20 {
                a.looked(&me, false, 100 + n as i64 + d, n);
                for kind in ["mined", "pool", "vault"] {
                    a.count(&me, kind, u64::MAX, 100 + n as i64 + d);
                    a.count(&me, kind, u64::MAX, 100 + n as i64 + d);
                }
            }
        }
        assert_eq!(a.totals.len(), TOTALS_MAX);
        assert!(a.totals.values().all(|t| t.days.len() == TOTALS_MAX && t.all == [u64::MAX; 3]));
        let last = format!("goose1{:058}", 19);
        assert!(a.totals.contains_key(&last), "the one in use stays");
        assert_eq!(shown(&a, &last, 138), [[u64::MAX; 3]; 3]);
        a.save(&dir).unwrap();
        assert!(std::fs::metadata(dir.join("activity.json")).unwrap().len() < 20_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_without_totals_or_with_a_bad_one_loads_without_them() {
        let dir = tmp("totals-bad");
        let path = dir.join("activity.json");
        // as every wallet before this one writes it: nothing is made up from the lines
        std::fs::write(&path, r#"{"items":[{"kind":"payout","amount":"5"}],"seen":null}"#).unwrap();
        let a = Activity::load(&dir);
        assert!(a.totals.is_empty() && a.items.len() == 1 && a.notice.is_none());
        std::fs::write(&path, r#"{"items":[],"totals":7}"#).unwrap();
        let a = Activity::load(&dir);
        assert!(a.totals.is_empty() && a.notice.is_none());
        std::fs::write(&path, r#"{"items":[],"totals":{
            "good":{"since":"5","at":"10","all":["1","2","3"],"days":{"10":["1","2","3"]}},
            "no-at":{"since":"5","all":["1","2","3"],"days":{}},
            "since":{"since":"x","all":["1","2","3"],"days":{}},
            "short":{"since":"5","all":["1","2"],"days":{}},
            "number":{"since":"5","all":[1,2,3],"days":{}},
            "negative":{"since":"5","all":["-1","2","3"],"days":{}},
            "day":{"since":"5","all":["1","2","3"],"days":{"x":["0","0","0"]}},
            "value":{"since":"5","all":["1","2","3"],"days":{"10":["0","0"]}}}}"#).unwrap();
        let a = Activity::load(&dir);
        assert_eq!(a.totals.keys().map(String::as_str).collect::<Vec<_>>(), ["good", "no-at"]);
        assert_eq!(a.totals["no-at"].at, 0);
        assert_eq!(shown(&a, "good", 10), [[1, 2, 3]; 3]);
        assert!(a.notice.is_none() && damaged(&dir).is_empty());
        // a bad line in the list costs that line only: the totals stay
        std::fs::write(&path, r#"{"items":[{"kind":7}],"totals":{"good":{"since":"5","at":"10","all":["1","2","3"],"days":{}}}}"#).unwrap();
        let a = Activity::load(&dir);
        assert!(a.items.is_empty() && a.notice.is_some());
        assert_eq!(shown(&a, "good", 10), [[0; 3], [0; 3], [1, 2, 3]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_file_merged_twice_counts_nothing_twice() {
        let dir = tmp("totals-held");
        let mut file = Activity::default();
        file.looked("me", false, 100, 1);
        file.count("me", "mined", 50, 100);
        file.save(&dir).unwrap();
        let main = std::fs::read(dir.join("activity.json")).unwrap();
        let mut held = Activity::default();
        held.looked("me", false, 101, 9);
        held.count("me", "mined", 30, 101);
        held.count("me", "pool", 4, 101);
        held.save(&dir).unwrap();
        std::fs::rename(dir.join("activity.json"), dir.join(HELD_FILE)).unwrap();
        std::fs::write(dir.join("activity.json"), main).unwrap();
        let mut a = Activity::load(&dir);
        // the larger "all", the older start, the days of the copy that goes further: never a sum, never days mixed
        assert_eq!(a.totals_at("me", 101).unwrap(), (1, [[30, 4, 0], [30, 4, 0], [50, 4, 0]]));
        let once = a.totals.clone();
        a.merge_totals(once.clone());
        a.merge_totals(once.clone());
        assert_eq!(a.totals, once);
        a.save(&dir).unwrap();
        assert_eq!(Activity::load(&dir).totals, once);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A save that can read a file again (the main one, then the held one) joins its totals with this run's.
    #[test]
    fn a_save_that_reads_a_file_again_joins_its_totals() {
        for late in ["activity.json", HELD_FILE] {
            let dir = tmp(&format!("totals-late-{late}"));
            let (main, held) = (dir.join("activity.json"), dir.join(HELD_FILE));
            let mut old = Activity::default();
            old.looked("me", false, 100, 1);
            old.count("me", "mined", 50, 100);
            let mut new = Activity::default();
            new.looked("me", false, 101, 9);
            new.count("me", "mined", 30, 101);
            // a folder in its place: the file cannot be read as the wallet starts
            std::fs::create_dir(dir.join(late)).unwrap();
            let mut a = if late == HELD_FILE {
                write(&main, &old.to_json()).unwrap();
                Activity::load(&dir)
            } else {
                let mut a = Activity::load(&dir);
                a.looked("me", false, 101, 9);
                a.count("me", "mined", 30, 101);
                a
            };
            std::fs::remove_dir(dir.join(late)).unwrap();
            if late == HELD_FILE {
                write(&held, &new.to_json()).unwrap();
            } else {
                write(&main, &old.to_json()).unwrap();
            }
            a.save(&dir).unwrap();
            let want = (1, [[30, 0, 0], [30, 0, 0], [50, 0, 0]]);
            assert_eq!(a.totals_at("me", 101), Some(want), "{late}");
            assert_eq!(Activity::load(&dir).totals_at("me", 101), Some(want), "{late}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Two copies of the last look joined: the part of the debt that was mining is not lost, whichever copy is kept.
    #[test]
    fn joining_two_last_looks_keeps_the_mining_debt() {
        for (h40, h50) in [(9, 10), (10, 9)] {
            let forty = Seen { addr: "me".into(), height: h40, owed: 40, owed_at: 8, owed_mined: 40, ..Seen::default() };
            let fifty = Seen { addr: "me".into(), height: h50, owed: 50, owed_at: 9, owed_mined: 0, ..Seen::default() };
            for (mine, other) in [(forty.clone(), fifty.clone()), (fifty, forty)] {
                let mut a = Activity::default();
                a.looked("me", false, 100, 1);
                a.count("me", "mined", 100, 100);
                a.seen = Some(mine);
                a.merge(vec![], Some(other));
                let s = a.seen.as_ref().unwrap();
                assert_eq!((s.owed, s.owed_at, s.owed_mined), (50, 9, 40));
                assert_eq!(shown(&a, "me", 100)[2][0], 60);
            }
        }
    }

    #[test]
    fn money_a_replaced_block_took_back_is_left_out_of_the_totals() {
        let seen = |addr: &str, owed, owed_mined, doubt| Seen { addr: addr.into(), owed, owed_mined, doubt, ..Seen::default() };
        let mut a = Activity::default();
        a.looked("me", false, 100, 1);
        a.count("me", "mined", 50, 100);
        a.count("me", "pool", 8, 100);
        a.looked("me", false, 101, 2);
        a.count("me", "payout", 30, 101);
        // what is owed counts only as far as it can have been mining; doubt counts whole
        for (owed, owed_mined, doubt, left) in [(0, 0, 0, 80), (50, 50, 0, 30), (50, 10, 0, 70), (0, 0, 40, 40), (90, 90, 40, 0)] {
            a.seen = Some(seen("me", owed, owed_mined, doubt));
            assert_eq!(shown(&a, "me", 101).map(|t| t[0]), [30u64.saturating_sub(80 - left), left, left]);
            assert_eq!(shown(&a, "me", 101)[2][1], 8, "drips are not mining");
        }
        assert_eq!(a.totals["me"].all[0], 80, "nothing stored is changed");
        // another wallet's debt is not this one's
        a.seen = Some(seen("other", 50, 50, 0));
        assert_eq!(shown(&a, "me", 101)[2][0], 80);
        // the address changes and the debt is forgotten with the last look: taken off for good, once
        a.seen = Some(seen("me", 50, 50, 0));
        assert!(a.looked("other", false, 101, 3));
        a.seen = Some(seen("other", 0, 0, 0));
        a.looked("me", false, 101, 4);
        assert_eq!(a.totals["me"].all, [30, 8, 0]);
        assert_eq!(a.totals["me"].days[&100], [0, 8, 0]);
        // a chain that started again: the totals start again
        assert!(a.looked("me", true, 101, 9));
        assert_eq!(a.totals_at("me", 101).unwrap(), (9, [[0; 3]; 3]));
    }
}
