//! What the app keeps besides the key file: `settings.json` (the two settings and the pool) and
//! `activity.json` (the sends this wallet made and what it saw come in). Small JSON files a person
//! can read; nothing secret is in them.

use std::path::Path;

use serde_json::{json, Value};

use crate::tracker::Status;

pub const ACTIVITY_MAX: usize = 200;
/// The signed bytes kept for sends in a block (so that a reorganisation can offer them again) take at most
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
    /// the weekly schedule) starts no mining until the person's next own instruction (they start mining, turn
    /// science on, or switch one of the two on again). Kept over a quit and a restart: only the person ends it.
    pub mining_waits: bool,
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

fn read(path: &Path) -> Option<Value> {
    let t = std::fs::read(path).ok()?;
    if t.len() > 1 << 20 {
        return None;
    }
    serde_json::from_slice(&t).ok()
}

impl Settings {
    pub fn load(dir: &Path) -> Settings {
        clean_leftovers(dir);
        let v = read(&dir.join("settings.json")).unwrap_or(Value::Null);
        // a wallet with no settings file yet is new: mining stays off until the person turns it on. A settings
        // file from before this setting existed keeps what it always had (on).
        // (a file that cannot be read is not a new wallet: it keeps the old default)
        let mining_default = dir.join("settings.json").exists();
        let s = Settings {
            threads: v.get("threads").and_then(Value::as_u64).unwrap_or(1) as usize,
            proxy: v.get("proxy").and_then(Value::as_str).unwrap_or("").to_string(),
            start_mining: v.get("start_mining").and_then(Value::as_bool).unwrap_or(mining_default),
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
        };
        // keys no wallet uses any more are not kept in the file
        if ["tuned", "tune_tries"].iter().any(|k| v.get(k).is_some()) {
            let _ = s.save(dir);
        }
        s
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        write(
            &dir.join("settings.json"),
            &json!({"threads": self.threads, "proxy": self.proxy, "start_mining": self.start_mining, "mining_toasts": self.mining_toasts, "idle_lock": self.idle_lock, "keep_in_tray": self.keep_in_tray, "language": self.language, "tray_hint_seen": self.tray_hint_seen, "own_node": self.own_node, "classic_mining": self.classic_mining,
                    "pool_url": self.pool_url, "solo": self.solo, "gpu_on": self.gpu_on, "paused_until": self.paused_until,
                    "pause_on_battery": self.pause_on_battery, "temp_limit_c": self.temp_limit_c, "gpu_pct": self.gpu_pct,
                    "science_held": self.science_held, "sci_user": self.sci_user, "fetchers": self.fetchers,
                    "allow_move_to": self.allow_move_to, "schedule_on": self.schedule_on,
                    "schedule": crate::schedule::to_json(&self.schedule), "schedule_done": self.schedule_done,
                    "running": self.running, "mining_waits": self.mining_waits}),
        )
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub kind: String, // "sent", "received", "closed" (came in while the wallet was closed), "pool" or "vault"
    pub amount: u64,
    pub fee: u64,
    pub other: Option<String>,
    pub id: Option<String>,
    pub nonce: Option<u64>,
    pub height: Option<u64>,
    pub time: u64,
    pub status: Status, // "on its way", "in block N", "refused (CODE)"
    /// The signed send while it is on its way, and until its block is deep (hex, public once sent): sent
    /// again if a node lost it or a reorganisation dropped it.
    pub raw: Option<String>,
    /// Not kept in the file: the account's number passed this send in a tick that found nothing, so what it
    /// cost is already in the balance the wallet measures changes from.
    pub absorbed: bool,
}

/// The balance and number this wallet last saw for its address, kept with Activity so that the first look
/// after a start can tell what came in while the wallet was closed.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub addr: String,
    pub balance: u64,
    pub nonce: u64,
    /// The chain height of that look: a node that is behind never replaces a later look.
    pub height: u64,
}

#[derive(Default)]
pub struct Activity {
    pub items: Vec<Item>, // oldest first
    pub seen: Option<Seen>,
    /// What the Activity tab says about the file, when something was wrong with it (`wallet.activity`'s `notice`).
    pub notice: Option<String>,
    /// activity.json could not be read (another program holds it) or a damaged one could not be copied aside:
    /// nothing is written over it. The list lives in memory, and each save tries the file again.
    hold: bool,
}

/// A send is never refused over this file: whatever is wrong with it, the wallet keeps working and says so.
const SAFE: &str = "Your GOOSE is safe: it is on the chain, not in this file.";

/// Reads one item; None for one that cannot be read (it is left out, and counted).
fn item_of(x: &Value) -> Option<Item> {
    let s = |k: &str| x.get(k).and_then(Value::as_str).map(str::to_string);
    let n = |k: &str| x.get(k).and_then(Value::as_str).and_then(|t| t.parse::<u64>().ok());
    Some(Item {
        kind: s("kind")?,
        amount: n("amount")?,
        fee: n("fee").unwrap_or(0),
        other: s("other"),
        id: s("id"),
        nonce: n("nonce"),
        height: n("height"),
        time: n("time").unwrap_or(0),
        status: Status::parse(&s("status").unwrap_or_default()),
        raw: s("raw").filter(|r| r.len() <= 16_384 && r.bytes().all(|b| b.is_ascii_hexdigit())),
        absorbed: false,
    })
}

/// What a read of activity.json found.
enum Read {
    Missing,
    /// Could not be read at all (held by another program, no permission): the text of the error.
    Unreadable(String),
    /// The items and last look, and how many lines could not be read (whole-file damage: None).
    Items(Vec<Item>, Option<Seen>, usize),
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
    let items: Vec<Item> = list.iter().filter_map(item_of).collect();
    let bad = list.len() - items.len();
    let seen = v.get("seen").and_then(|x| {
        let n = |k: &str| x.get(k).and_then(Value::as_str).and_then(|t| t.parse::<u64>().ok());
        Some(Seen { addr: x.get("addr")?.as_str()?.to_string(), balance: n("balance")?, nonce: n("nonce")?, height: n("height").unwrap_or(0) })
    });
    Read::Items(items, seen, bad)
}

/// The order of copies written in one second: `damaged-<t>` first, then `damaged-<t>-1`, `-2`, ... (by number,
/// not by text: "-10" comes after "-9").
fn copy_order(f: &str) -> (u64, u64) {
    let rest = f.strip_prefix("activity.json.damaged-").unwrap_or("");
    let mut p = rest.split('-').map(|n| n.parse::<u64>().unwrap_or(0));
    (p.next().unwrap_or(0), p.next().unwrap_or(0))
}

/// The copies of a damaged activity.json beside it, newest first (by when they were written; copies with the
/// same time, as Windows often gives files written in one moment, by their names' numbers).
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
    v.sort_by_key(|(t, f)| std::cmp::Reverse((*t, copy_order(f))));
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
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // a number past every copy of this second, never one a pruned copy had (a reused name would sort as the oldest
    // where the times tie)
    let next = had.iter().filter(|(_, f)| copy_order(f).0 == t).map(|(_, f)| copy_order(f).1 + 1).max();
    let mut k = next.unwrap_or(0);
    let mut name = if k == 0 { format!("activity.json.damaged-{t}") } else { format!("activity.json.damaged-{t}-{k}") };
    while dir.join(&name).exists() {
        k += 1;
        name = format!("activity.json.damaged-{t}-{k}");
    }
    let to = dir.join(&name);
    std::fs::write(&to, &bytes).map_err(|e| e.to_string())?;
    if std::fs::read(&to).ok().as_deref() != Some(&bytes[..]) {
        let _ = std::fs::remove_file(&to);
        return Err("the copy did not come out the same".into());
    }
    for (_, f) in had.iter().skip(DAMAGED_KEPT - 1) {
        let _ = std::fs::remove_file(dir.join(f));
    }
    Ok(name)
}

/// Where the list goes while activity.json is on hold, so that a send made then is written down before it goes
/// out; taken back in (and removed) once activity.json can be written again.
const HELD_FILE: &str = "activity.json.held";

/// The key that tells two copies of one line apart from two lines.
fn key(i: &Item) -> (String, Option<String>, u64, Option<u64>, u64) {
    match &i.id {
        Some(id) => (i.kind.clone(), Some(id.clone()), 0, None, 0),
        None => (i.kind.clone(), None, i.amount, i.height, i.time),
    }
}

impl Activity {
    /// Never refuses: a damaged file is copied aside first (and a new list starts, or the readable lines are
    /// kept), a file that cannot be read is left alone, and either way the Activity tab says what happened.
    /// (The safety gap was found by SidGrip, community PR #74.)
    pub fn load(dir: &Path) -> Activity {
        let mut a = Activity::load_main(dir);
        // what a run kept while the file was on hold: newer than the file, so it wins where both have a line
        if let Read::Items(items, seen, _) = read_activity(&dir.join(HELD_FILE)) {
            let older = std::mem::replace(&mut a.items, items);
            let older_seen = std::mem::replace(&mut a.seen, seen);
            a.merge(older, older_seen);
        }
        a
    }

    fn load_main(dir: &Path) -> Activity {
        let path = dir.join("activity.json");
        match read_activity(&path) {
            Read::Missing => Activity::default(),
            Read::Items(items, seen, 0) => Activity { items, seen, ..Activity::default() },
            Read::Unreadable(e) => Activity {
                notice: Some(format!("The wallet could not read its activity list ({e}). Close other programs that may hold the file, such as an antivirus or a sync folder, then restart the wallet. Until then new activity is written to activity.json.held beside it. {SAFE}")),
                hold: true,
                ..Activity::default()
            },
            r => {
                let (items, seen, what) = match r {
                    Read::Items(items, seen, bad) => (items, seen, format!("{bad} lines of the activity list could not be read and are left out")),
                    _ => (vec![], None, "The activity list was damaged and a new one was started".to_string()),
                };
                match copy_aside(&path) {
                    Ok(name) => Activity {
                        items,
                        seen,
                        notice: Some(format!("{what}. The old file is saved beside it as {name}. {SAFE}")),
                        hold: false,
                    },
                    // never written over without a copy: the list lives in memory until a copy can be made
                    Err(e) => Activity {
                        items,
                        seen,
                        notice: Some(format!("{what}, and the old file could not be copied aside ({e}), so the wallet does not write over it. Restart the wallet once other programs let go of the folder. {SAFE}")),
                        hold: true,
                    },
                }
            }
        }
    }

    /// An error only when nothing could be written at all (then a send is not posted: it must be written down
    /// before it goes out). While activity.json is on hold the list goes to activity.json.held instead.
    pub fn save(&mut self, dir: &Path) -> Result<(), String> {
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
            return write(&dir.join(HELD_FILE), &v); // activity.json stays as it is
        }
        write(&dir.join("activity.json"), &v)?;
        let _ = std::fs::remove_file(dir.join(HELD_FILE));
        Ok(())
    }

    /// Lines from another copy of the list (`theirs`, older) joined with these: one line each, these first where
    /// both have it, in time order. The newer last look wins.
    fn merge(&mut self, theirs: Vec<Item>, seen: Option<Seen>) {
        let mine = std::mem::take(&mut self.items);
        let have: std::collections::HashSet<_> = mine.iter().map(key).collect();
        let mut all: Vec<Item> = theirs.into_iter().filter(|i| !have.contains(&key(i))).collect();
        all.extend(mine);
        all.sort_by_key(|i| i.time);
        for i in all {
            self.push(i);
        }
        if seen.as_ref().map(|s| s.height) > self.seen.as_ref().map(|s| s.height) {
            self.seen = seen;
        }
    }

    fn to_json(&self) -> Value {
        let items: Vec<Value> = self
            .items
            .iter()
            .map(|i| {
                json!({"kind": i.kind, "amount": i.amount.to_string(), "fee": i.fee.to_string(), "other": i.other,
                       "id": i.id, "nonce": i.nonce.map(|x| x.to_string()), "height": i.height.map(|x| x.to_string()),
                       "time": i.time.to_string(), "status": i.status.text(), "raw": i.raw})
            })
            .collect();
        let seen = self.seen.as_ref().map(|s| {
            json!({"addr": s.addr, "balance": s.balance.to_string(), "nonce": s.nonce.to_string(), "height": s.height.to_string()})
        });
        json!({"items": items, "seen": seen})
    }

    /// While on hold: tries the file again. When it can be read (and, if damaged, copied aside), what it holds
    /// comes first, then what this run added in memory, and saving goes on as usual. True when saving may go on.
    fn retake(&mut self, dir: &Path) -> bool {
        let file = Activity::load_main(dir);
        if file.hold {
            return false;
        }
        self.merge(file.items, file.seen);
        self.notice = file.notice;
        self.hold = false;
        true
    }

    /// Adds an item; past ACTIVITY_MAX the oldest settled items go. Payouts and other lines with no
    /// send's id (they come with nearly every block) have their own ACTIVITY_MAX, so they never push out
    /// a send or a receipt that has one. A send on its way is never dropped: it holds a nonce and the
    /// signed send that is offered again.
    pub fn push(&mut self, i: Item) {
        self.items.push(i);
        let mut kept: usize = self
            .items
            .iter()
            .filter(|x| matches!(x.status, Status::InBlock(_)))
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
                    if over > 0 && of_it(x) && !x.status.is_pending() {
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
    fn keys_no_wallet_uses_are_dropped_from_the_file() {
        let dir = std::env::temp_dir().join(format!("goose-store-old-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"threads": 3, "tuned": {"threads": 2}, "tune_tries": 1}"#).unwrap();
        assert_eq!(Settings::load(&dir).threads, 3);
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
        let mut a = Activity { seen: Some(Seen { addr: "goose1x".into(), balance: 7, nonce: 2, height: 9 }), ..Activity::default() };
        a.save(&dir).unwrap();
        assert_eq!(Activity::load(&dir).seen, a.seen);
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
        };
        let mut a = Activity::default();
        a.push(item("sent", Some("a"), 1));
        for n in 0..(ACTIVITY_MAX as u64 * 3) {
            a.push(item(if n % 2 == 0 { "pool" } else { "vault" }, None, n + 2));
        }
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
               time: 9, status, raw, absorbed: false }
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
}
