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
        Settings {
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
        }
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        write(
            &dir.join("settings.json"),
            &json!({"threads": self.threads, "proxy": self.proxy, "start_mining": self.start_mining, "mining_toasts": self.mining_toasts, "idle_lock": self.idle_lock, "keep_in_tray": self.keep_in_tray, "language": self.language, "tray_hint_seen": self.tray_hint_seen, "own_node": self.own_node,
                    "pool_url": self.pool_url, "solo": self.solo, "gpu_on": self.gpu_on, "paused_until": self.paused_until,
                    "pause_on_battery": self.pause_on_battery, "temp_limit_c": self.temp_limit_c, "gpu_pct": self.gpu_pct,
                    "science_held": self.science_held, "sci_user": self.sci_user, "fetchers": self.fetchers,
                    "allow_move_to": self.allow_move_to, "schedule_on": self.schedule_on,
                    "schedule": crate::schedule::to_json(&self.schedule), "schedule_done": self.schedule_done}),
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

pub struct Activity {
    pub items: Vec<Item>, // oldest first
    pub seen: Option<Seen>,
}

impl Activity {
    pub fn load(dir: &Path) -> Activity {
        let v = read(&dir.join("activity.json")).unwrap_or(Value::Null);
        let items = v
            .get("items")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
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
                    })
                    .collect()
            })
            .unwrap_or_default();
        let seen = v.get("seen").and_then(|x| {
            let n = |k: &str| x.get(k).and_then(Value::as_str).and_then(|t| t.parse::<u64>().ok());
            Some(Seen { addr: x.get("addr")?.as_str()?.to_string(), balance: n("balance")?, nonce: n("nonce")?, height: n("height").unwrap_or(0) })
        });
        Activity { items, seen }
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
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
        write(&dir.join("activity.json"), &json!({"items": items, "seen": seen}))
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
    fn the_last_seen_balance_is_kept_on_disk() {
        let dir = std::env::temp_dir().join(format!("goose-store-seen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Activity::load(&dir).seen, None);
        let a = Activity { items: vec![], seen: Some(Seen { addr: "goose1x".into(), balance: 7, nonce: 2, height: 9 }) };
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
        let mut a = Activity { items: vec![], seen: None };
        a.push(item("sent", Some("a"), 1));
        for n in 0..(ACTIVITY_MAX as u64 * 3) {
            a.push(item(if n % 2 == 0 { "pool" } else { "vault" }, None, n + 2));
        }
        assert_eq!(a.items.len(), ACTIVITY_MAX + 1);
        assert_eq!(a.items[0].kind, "sent", "the send is still there");
        assert_eq!(a.items.last().unwrap().height, Some(ACTIVITY_MAX as u64 * 3 + 1), "the newest payouts stay");
    }
}
