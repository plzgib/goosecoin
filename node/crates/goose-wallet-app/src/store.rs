//! What the app keeps besides the key file: `settings.json` (the two settings and the pool) and
//! `activity.json` (the sends this wallet made and what it saw come in). Small JSON files a person
//! can read; nothing secret is in them.

use std::path::Path;

use serde_json::{json, Value};

use crate::tracker::Status;

pub const ACTIVITY_MAX: usize = 200;
/// The signed bytes kept for deep/ordinary sends in a block take at most this much of activity.json.
const RAW_KEPT_MAX: usize = 400_000;
/// Recovery storage ceiling for unsettled (pending + shallow confirmed) sends before send admission
/// pauses new sends, keeping activity.json strictly bounded without ever dropping shallow recovery data.
pub const RAW_RECOVERY_MAX: usize = 1_500_000;
/// Max bytes read back from activity.json (large enough for RAW_RECOVERY_MAX plus JSON overhead).
const ACTIVITY_FILE_MAX: usize = 4 << 20;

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
        }
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        write(
            &dir.join("settings.json"),
            &json!({"threads": self.threads, "proxy": self.proxy, "start_mining": self.start_mining, "mining_toasts": self.mining_toasts, "idle_lock": self.idle_lock, "keep_in_tray": self.keep_in_tray, "tray_hint_seen": self.tray_hint_seen, "own_node": self.own_node,
                    "pool_url": self.pool_url, "solo": self.solo, "gpu_on": self.gpu_on, "paused_until": self.paused_until,
                    "pause_on_battery": self.pause_on_battery, "temp_limit_c": self.temp_limit_c, "gpu_pct": self.gpu_pct,
                    "science_held": self.science_held, "sci_user": self.sci_user, "fetchers": self.fetchers,
                    "allow_move_to": self.allow_move_to}),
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
    /// Set when an existing `activity.json` could not be read or parsed; prevents silently overwriting
    /// damaged history or sending with a lost pending-nonce journal until resolved.
    pub load_error: Option<String>,
}

fn backup_corrupt_activity(path: &Path) {
    let bak = path.with_file_name("activity.json.corrupt");
    if !bak.exists() {
        let _ = std::fs::copy(path, &bak);
    }
}

fn is_shallow_sent(x: &Item, tip: Option<u64>) -> bool {
    if x.kind != "sent" || x.raw.is_none() {
        return false;
    }
    match x.status {
        Status::InBlock(at) => tip.is_none_or(|t| crate::tracker::depth(t, at) < crate::tracker::DEEP),
        _ => false,
    }
}

impl Activity {
    pub fn load(dir: &Path) -> Activity {
        let path = dir.join("activity.json");
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Activity {
                    items: vec![],
                    seen: None,
                    load_error: None,
                };
            }
            Err(e) => {
                let msg = format!("cannot read activity.json: {e}");
                eprintln!("warning: {msg}");
                return Activity {
                    items: vec![],
                    seen: None,
                    load_error: Some(msg),
                };
            }
        };
        if bytes.len() > ACTIVITY_FILE_MAX {
            backup_corrupt_activity(&path);
            let msg = format!("activity.json is too large ({} bytes)", bytes.len());
            eprintln!("warning: {msg}");
            return Activity {
                items: vec![],
                seen: None,
                load_error: Some(msg),
            };
        }
        let v: Value = match serde_json::from_slice::<Value>(&bytes) {
            Ok(v) if v.is_object() => v,
            Ok(_) => {
                backup_corrupt_activity(&path);
                let msg = "activity.json is not a JSON object".to_string();
                eprintln!("warning: {msg}");
                return Activity {
                    items: vec![],
                    seen: None,
                    load_error: Some(msg),
                };
            }
            Err(e) => {
                backup_corrupt_activity(&path);
                let msg = format!("activity.json is damaged: {e}");
                eprintln!("warning: {msg}");
                return Activity {
                    items: vec![],
                    seen: None,
                    load_error: Some(msg),
                };
            }
        };
        let fail_corrupt = |msg: String| {
            backup_corrupt_activity(&path);
            eprintln!("warning: {msg}");
            Activity {
                items: vec![],
                seen: None,
                load_error: Some(msg),
            }
        };
        let opt_str = |x: &Value, idx: usize, k: &str| -> Result<Option<String>, String> {
            match x.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(format!("activity.json item {idx} has a non-string {k}")),
            }
        };
        let opt_u64 = |x: &Value, idx: usize, k: &str| -> Result<Option<u64>, String> {
            match x.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => s
                    .parse::<u64>()
                    .map(Some)
                    .map_err(|_| format!("activity.json item {idx} has an invalid {k}")),
                Some(_) => Err(format!("activity.json item {idx} has a non-string {k}")),
            }
        };
        let mut items = Vec::new();
        if let Some(raw_items) = v.get("items") {
            let Some(arr) = raw_items.as_array() else {
                return fail_corrupt("activity.json has a non-array items field".into());
            };
            for (idx, x) in arr.iter().enumerate() {
                if !x.is_object() {
                    return fail_corrupt(format!("activity.json item {idx} is not an object"));
                }
                let Ok(Some(kind)) = opt_str(x, idx, "kind") else {
                    return fail_corrupt(format!("activity.json item {idx} is missing or invalid kind"));
                };
                let Ok(Some(amount)) = opt_u64(x, idx, "amount") else {
                    return fail_corrupt(format!("activity.json item {idx} is missing or invalid amount"));
                };
                let fee = match opt_u64(x, idx, "fee") {
                    Ok(v) => v.unwrap_or(0),
                    Err(e) => return fail_corrupt(e),
                };
                let other = match opt_str(x, idx, "other") {
                    Ok(v) => v,
                    Err(e) => return fail_corrupt(e),
                };
                let id = match opt_str(x, idx, "id") {
                    Ok(v) => v,
                    Err(e) => return fail_corrupt(e),
                };
                let nonce = match opt_u64(x, idx, "nonce") {
                    Ok(v) => v,
                    Err(e) => return fail_corrupt(e),
                };
                let height = match opt_u64(x, idx, "height") {
                    Ok(v) => v,
                    Err(e) => return fail_corrupt(e),
                };
                let time = match opt_u64(x, idx, "time") {
                    Ok(v) => v.unwrap_or(0),
                    Err(e) => return fail_corrupt(e),
                };
                let status = match opt_str(x, idx, "status") {
                    Ok(v) => Status::parse(&v.unwrap_or_default()),
                    Err(e) => return fail_corrupt(e),
                };
                let raw = match opt_str(x, idx, "raw") {
                    Ok(None) => None,
                    Ok(Some(r)) if r.len() <= 16_384 && goose_rules::codec::from_hex(&r).is_ok() => Some(r),
                    Ok(Some(_)) => return fail_corrupt(format!("activity.json item {idx} has an invalid raw field")),
                    Err(e) => return fail_corrupt(e),
                };
                items.push(Item {
                    kind,
                    amount,
                    fee,
                    other,
                    id,
                    nonce,
                    height,
                    time,
                    status,
                    raw,
                    absorbed: false,
                });
            }
        }
        let seen = match v.get("seen") {
            None | Some(Value::Null) => None,
            Some(x) if x.is_object() => {
                let n = |k: &str| x.get(k).and_then(Value::as_str).and_then(|t| t.parse::<u64>().ok());
                let (Some(addr), Some(balance), Some(nonce)) = (
                    x.get("addr").and_then(Value::as_str).map(str::to_string),
                    n("balance"),
                    n("nonce"),
                ) else {
                    return fail_corrupt("activity.json has a damaged seen record".into());
                };
                let height = match x.get("height") {
                    None | Some(Value::Null) => 0,
                    Some(Value::String(s)) => match s.parse::<u64>() {
                        Ok(h) => h,
                        Err(_) => return fail_corrupt("activity.json has an invalid seen.height".into()),
                    },
                    Some(_) => return fail_corrupt("activity.json has a non-string seen.height".into()),
                };
                Some(Seen {
                    addr,
                    balance,
                    nonce,
                    height,
                })
            }
            Some(_) => return fail_corrupt("activity.json has a non-object seen field".into()),
        };
        Activity {
            items,
            seen,
            load_error: None,
        }
    }

    /// Total hex bytes currently held for unsettled sends (pending or shallow confirmed < DEEP).
    pub fn recovery_bytes(&self) -> usize {
        let tip = self
            .items
            .iter()
            .filter_map(|x| match x.status {
                Status::InBlock(h) => Some(h),
                _ => None,
            })
            .chain(self.seen.as_ref().map(|s| s.height))
            .max();
        self.items
            .iter()
            .filter(|x| x.kind == "sent" && (x.status.is_pending() || is_shallow_sent(x, tip)))
            .filter_map(|x| x.raw.as_ref().map(String::len))
            .sum()
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        if let Some(err) = &self.load_error {
            return Err(format!(
                "activity history could not be loaded ({err}): inspect or remove activity.json before saving"
            ));
        }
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
    /// a send or a receipt that has one. Pending sends and shallow confirmed sends (< DEEP) with signed
    /// recovery bytes are preserved so reorgs can still rebroadcast them.
    pub fn push(&mut self, i: Item) {
        self.items.push(i);
        let tip = self
            .items
            .iter()
            .filter_map(|x| match x.status {
                Status::InBlock(h) => Some(h),
                _ => None,
            })
            .chain(self.seen.as_ref().map(|s| s.height))
            .max();
        let mut kept: usize = self
            .items
            .iter()
            .filter(|x| matches!(x.status, Status::InBlock(_)))
            .filter_map(|x| x.raw.as_ref().map(String::len))
            .sum();
        // Clear signed bytes past RAW_KEPT_MAX only on deep (or non-sent) confirmed entries;
        // shallow confirmed sends keep recovery data until settlement (bounded by send admission).
        for x in self.items.iter_mut().filter(|x| matches!(x.status, Status::InBlock(_))) {
            if is_shallow_sent(x, tip) {
                continue;
            }
            if let Some(r) = &x.raw {
                if kept > RAW_KEPT_MAX {
                    kept -= r.len();
                    x.raw = None;
                }
            }
        }
        for income in [true, false] {
            let of_it = |x: &Item| (x.kind != "sent" && x.id.is_none()) == income;
            let mut over = self.items.iter().filter(|x| of_it(x)).count().saturating_sub(ACTIVITY_MAX);
            if over > 0 {
                self.items.retain(|x| {
                    if over > 0 && of_it(x) && !x.status.is_pending() && !is_shallow_sent(x, tip) {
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
        let a = Activity {
            items: vec![],
            seen: Some(Seen { addr: "goose1x".into(), balance: 7, nonce: 2, height: 9 }),
            load_error: None,
        };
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
        let mut a = Activity { items: vec![], seen: None, load_error: None };
        a.push(item("sent", Some("a"), 1));
        for n in 0..(ACTIVITY_MAX as u64 * 3) {
            a.push(item(if n % 2 == 0 { "pool" } else { "vault" }, None, n + 2));
        }
        assert_eq!(a.items.len(), ACTIVITY_MAX + 1);
        assert_eq!(a.items[0].kind, "sent", "the send is still there");
        assert_eq!(a.items.last().unwrap().height, Some(ACTIVITY_MAX as u64 * 3 + 1), "the newest payouts stay");
    }

    #[test]
    fn damaged_activity_file_is_backed_up_and_never_silently_overwritten() {
        let dir = std::env::temp_dir().join(format!("goose-store-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("activity.json");
        std::fs::write(&path, "{not valid json").unwrap();
        let a = Activity::load(&dir);
        assert!(a.load_error.is_some(), "corrupt activity.json must surface a load_error");
        assert_eq!(
            std::fs::read_to_string(dir.join("activity.json.corrupt")).unwrap(),
            "{not valid json"
        );
        assert!(a.save(&dir).is_err(), "must refuse to overwrite damaged activity.json");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not valid json");
        let _ = std::fs::remove_dir_all(&dir);

        // Structurally corrupt JSON (valid JSON object, but damaged metadata/raw) must also surface load_error.
        for (tag, payload) in [
            ("bad-amount", r#"{"items":[{"kind":"sent","amount":"not-a-number","status":"on its way"}]}"#),
            ("bad-nonce", r#"{"items":[{"kind":"sent","amount":"1","nonce":"bad","status":"on its way"}]}"#),
            ("bad-status", r#"{"items":[{"kind":"sent","amount":"1","status":42}]}"#),
            ("odd-raw", r#"{"items":[{"kind":"sent","amount":"1","status":"on its way","raw":"abc"}]}"#),
            ("upper-raw", r#"{"items":[{"kind":"sent","amount":"1","status":"on its way","raw":"AABB"}]}"#),
        ] {
            let d = std::env::temp_dir().join(format!("goose-store-corrupt-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("activity.json"), payload).unwrap();
            let loaded = Activity::load(&d);
            assert!(loaded.load_error.is_some(), "{tag}: malformed journal must surface load_error");
            assert!(loaded.save(&d).is_err(), "{tag}: must refuse to overwrite damaged journal");
            assert_eq!(std::fs::read_to_string(d.join("activity.json.corrupt")).unwrap(), payload);
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn shallow_confirmed_sends_keep_raw_bytes_and_survive_history_pruning() {
        let mut a = Activity {
            items: vec![],
            seen: Some(Seen { addr: "goose1x".into(), balance: 0, nonce: 1, height: 5000 }),
            load_error: None,
        };
        let raw_hex = "ab".repeat(5_000); // 10_000 hex chars
        // Old deep send (height 100 -> depth 4901 >= DEEP): eligible for raw stripping first.
        a.push(Item {
            kind: "sent".into(),
            amount: 1,
            fee: 1,
            other: None,
            id: Some("deep0".into()),
            nonce: Some(0),
            height: Some(100),
            time: 1,
            status: Status::InBlock(100),
            raw: Some(raw_hex.clone()),
            absorbed: false,
        });
        // 50 shallow confirmed sends (height 4990..5000 -> depth <= 11 < DEEP): total > RAW_KEPT_MAX.
        for k in 0..50u64 {
            a.push(Item {
                kind: "sent".into(),
                amount: 1,
                fee: 1,
                other: None,
                id: Some(format!("shallow-{k}")),
                nonce: Some(k + 1),
                height: Some(4990 + (k % 10)),
                time: k + 2,
                status: Status::InBlock(4990 + (k % 10)),
                raw: Some(raw_hex.clone()),
                absorbed: false,
            });
        }
        // Push 250 incoming receipts (non-income bucket, since id is Some) past ACTIVITY_MAX.
        for k in 0..250u64 {
            a.push(Item {
                kind: "received".into(),
                amount: 1,
                fee: 0,
                other: None,
                id: Some(format!("rx-{k}")),
                nonce: None,
                height: Some(5000),
                time: 100 + k,
                status: Status::InBlock(5000),
                raw: None,
                absorbed: false,
            });
        }
        assert!(
            a.items.iter().find(|x| x.id.as_deref() == Some("deep0")).is_none_or(|x| x.raw.is_none()),
            "deep send should shed raw bytes or age out first"
        );
        for k in 0..50u64 {
            let id = format!("shallow-{k}");
            let found = a.items.iter().find(|x| x.id.as_deref() == Some(id.as_str()));
            assert!(found.is_some_and(|x| x.raw.is_some()), "shallow send {id} must keep recovery bytes");
        }
    }
}
