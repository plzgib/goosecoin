//! How fast each worker of Kessler@Home team 79 (GOOSECOIN) is doing science, for `GET /pool/science` (a Rust
//! node addition, read-only). The pool reads the project's public statistics files `/stats/user.gz` and
//! `/stats/host.gz` itself, at most once an hour and only when someone asks, keeps the last good answer in
//! memory and serves that: wallets never contact the statistics site.
//!
//! Hosts are the workers. A host belongs to the team when its user does. Of a team user only the public
//! Kessler@Home user name is served, with any `[goose:...]` link code taken out and cleaned (`name`); of a host
//! its numbers and the name of its graphics card model, cleaned. No user id, cpid or host name is served. To
//! say since when a host is on the team (`first_seen`) the pool keeps, in `science.json` in its folder, the
//! team's host ids with the first and last UTC day it saw each on the team; that file is never served. Every
//! size is bounded. Nothing here touches the chain or the pool's shares.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use super::team::{gunzip, Source, KEEP, MAX_XML, RETRY, TEAM};

/// The most a packed file may be (both the user and the host file): about 1 MB for four thousand hosts.
pub const MAX_PACKED: usize = 4 << 20;
/// The pool's file of the days it saw each team host.
pub const FILE: &str = "science.json";
/// The most team hosts counted; the rest of the file is not read.
const MAX_HOSTS: usize = 200_000;
/// The most workers an answer lists, and the longest card name kept.
const SHOWN: usize = 100;
const GPU_LEN: usize = 48;
/// The longest user name served, in characters, and the most of a raw name looked at.
const NAME_LEN: usize = 40;
const NAME_RAW: usize = 1024;
/// The most of one host's `misc` text looked at.
const MISC_MAX: usize = 64 << 10;
/// BOINC's recent average credit halves every 7 days; it is credit per day.
const HALF_LIFE: f64 = 7.0 * 86_400.0;
/// A host not seen on the team for this many days is forgotten (back later, it counts from that day).
const GONE_DAYS: u64 = 30;
/// The most hosts the pool's file keeps (the ones seen most recently stay), and the largest file read back
/// (a full file is about 1.3 MB).
const KEPT: usize = 50_000;
const MAX_FILE: u64 = 8 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Worker {
    /// The host's id: used for `first_seen` only, never served.
    pub host: u64,
    /// The user's public Kessler@Home name, code taken out and cleaned (None when nothing is left).
    pub name: Option<String>,
    pub gpu: Option<String>,
    pub credit: u64,
    pub credit_hour: f64,
    /// The last contact, rounded down to the start of its UTC day.
    pub last_seen: Option<u64>,
}

/// What one read of the two files found: the fastest workers, how many team hosts there are, and the ids of
/// all counted team hosts (for `first_seen`).
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub top: Vec<Worker>,
    pub count: usize,
    pub hosts: Vec<u64>,
}

fn field<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let i = s.find(&format!("<{name}>"))? + name.len() + 2;
    Some(s[i..i + s[i..].find(&format!("</{name}>"))?].trim())
}

fn num(s: &str, name: &str) -> Option<f64> {
    field(s, name)?
        .parse::<f64>()
        .ok()
        .filter(|c| c.is_finite() && *c >= 0.0)
}

fn whole(s: &str, name: &str) -> Option<u64> {
    field(s, name)?.parse::<u64>().ok()
}

/// Credit an hour from BOINC's recent average (credit a day, stamped at `at`), decayed to `now`.
/// A stamp in the future is not decayed; the answer is never negative.
pub fn per_hour(expavg: f64, at: f64, now: u64) -> f64 {
    let age = (now as f64 - at).max(0.0);
    let v = expavg * 0.5f64.powf(age / HALF_LIFE) / 24.0;
    if v.is_finite() && v > 0.0 {
        v
    } else {
        0.0
    }
}

/// The first card's model name from a host's `misc` JSON: at most 48 characters of `A-Za-z0-9 ._()+-/`,
/// else None.
fn gpu(host: &str) -> Option<String> {
    let misc = field(host, "misc")?;
    let misc = misc.strip_prefix("<![CDATA[").unwrap_or(misc);
    let misc = misc.strip_suffix("]]>").unwrap_or(misc);
    if misc.len() > MISC_MAX {
        return None;
    }
    let v: Value = serde_json::from_str(misc).ok()?;
    let m: String = v
        .get("gpus")?
        .get(0)?
        .get("model")?
        .as_str()?
        .chars()
        .take(GPU_LEN)
        .collect();
    let m = m.trim();
    let ok = |c: char| c.is_ascii_alphanumeric() || " ._()+-/".contains(c);
    (!m.is_empty() && m.chars().all(ok)).then(|| m.to_string())
}

/// XML text as written by BOINC's export: the five named entities and `&#N;` / `&#xH;` read back; anything
/// else that starts with `&` stays as it is.
pub(crate) fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let got = end.and_then(|e| {
            let c = match &rest[1..e] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                n => {
                    let v = match n.strip_prefix("#x").or_else(|| n.strip_prefix("#X")) {
                        Some(h) if !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()) => u32::from_str_radix(h, 16).ok(),
                        Some(_) => None,
                        None => n
                            .strip_prefix('#')
                            .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
                            .and_then(|d| d.parse::<u32>().ok()),
                    };
                    char::from_u32(v?)?
                }
            };
            Some((c, e))
        });
        match got {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Characters that are never shown: control characters and the invisible ones that can hide or turn text
/// (soft hyphen, zero-width and direction marks, separators, word joiners, byte order mark, specials).
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c as u32, 0xAD | 0x034F | 0x061C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F
            | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF
            | 0xFFA0 | 0xFFF0..=0xFFFF | 0xE0000..=0xE0FFF)
}

/// A user's public Kessler@Home name as served: XML read back, spacing made plain spaces, invisible
/// characters dropped (so none can hide a code), then every link code taken out: anything that starts with
/// `[goose` and a character that is no ASCII letter or digit (any case; `[GOOSECOIN]` stays) up to its `]`
/// within 48 characters, or to the end of the name when no `]` comes; then runs of spaces made one, at most
/// 40 characters. None when nothing is left. The name is not an identity: two users can have the same or
/// look-alike names.
pub fn clean_name(raw: &str) -> Option<String> {
    let raw = raw.strip_prefix("<![CDATA[").and_then(|r| r.strip_suffix("]]>")).unwrap_or(raw);
    let cut = raw.char_indices().nth(NAME_RAW).map_or(raw.len(), |(i, _)| i);
    let mut s: String = unescape(&raw[..cut])
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !hidden(*c))
        .collect();
    // a code starts with `[goose` and a character that is no ASCII letter or digit (`[GOOSECOIN]` stays)
    let mut from = 0;
    while let Some(k) = s[from..].to_ascii_lowercase().find("[goose") {
        let i = from + k;
        if s[i + 6..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) {
            from = i + 6;
            continue;
        }
        match s[i..].char_indices().take(48).find(|(_, c)| *c == ']') {
            Some((j, _)) => s.replace_range(i..i + j + 1, " "),
            None => s.replace_range(i.., ""),
        }
        from = i;
    }
    let mut out = String::new();
    for c in s.chars() {
        if c == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        out.push(c);
    }
    let out: String = out.trim_end().chars().take(NAME_LEN).collect();
    let out = out.trim_end();
    (!out.is_empty()).then(|| out.to_string())
}

/// The users on `team` in BOINC's user export, each with its served name; None when the file holds no user
/// at all. At most `MAX_HOSTS` users are kept.
fn team_users(xml: &[u8], team: u64) -> Option<HashMap<u64, Option<String>>> {
    let text = String::from_utf8_lossy(xml);
    let (mut seen, mut ours) = (false, HashMap::new());
    for part in text.split("<user>").skip(1) {
        let part = part.split("</user>").next().unwrap_or("");
        let Some(id) = whole(part, "id") else { continue };
        seen = true;
        if whole(part, "teamid") == Some(team) && ours.len() < MAX_HOSTS {
            ours.insert(id, field(part, "name").and_then(clean_name));
        }
    }
    seen.then_some(ours)
}

/// The fastest 100 workers (hosts whose user is in `users`), fastest first, how many team hosts there are
/// (at most 200,000 are counted) and their ids, read at `now`. None when the host file holds no entry that
/// reads (damaged or not the export).
fn top_workers(users: &HashMap<u64, Option<String>>, host_xml: &[u8], now: u64) -> Option<Found> {
    let text = String::from_utf8_lossy(host_xml);
    let (mut seen, mut out, mut hosts) = (false, Vec::new(), Vec::new());
    let order = |a: &Worker, b: &Worker| b.credit_hour.total_cmp(&a.credit_hour).then(b.credit.cmp(&a.credit));
    for part in text.split("<host>").skip(1) {
        let part = part.split("</host>").next().unwrap_or("");
        let (Some(host), Some(user)) = (whole(part, "id"), whole(part, "userid")) else {
            continue;
        };
        seen = true;
        let Some(name) = users.get(&user) else { continue };
        hosts.push(host);
        let at = num(part, "expavg_time").unwrap_or(0.0);
        out.push(Worker {
            host,
            name: name.clone(),
            gpu: gpu(part),
            credit: num(part, "total_credit").unwrap_or(0.0) as u64,
            credit_hour: per_hour(num(part, "expavg_credit").unwrap_or(0.0), at, now),
            last_seen: num(part, "rpc_time").map(|t| t as u64 / 86_400 * 86_400),
        });
        if out.len() >= 4 * SHOWN {
            out.select_nth_unstable_by(SHOWN - 1, order);
            out.truncate(SHOWN);
        }
        if hosts.len() >= MAX_HOSTS {
            break;
        }
    }
    if !seen {
        return None;
    }
    out.sort_by(order);
    out.truncate(SHOWN);
    Some(Found { top: out, count: hosts.len(), hosts })
}

/// `top_workers` for the two files' bytes (the user file is read only for the team's users and their names).
#[cfg(test)]
pub fn workers(user_xml: &[u8], host_xml: &[u8], team: u64, now: u64) -> Option<Found> {
    top_workers(&team_users(user_xml, team)?, host_xml, now)
}

/// The listed part of the answer, as JSON; `first` gives a host's first UTC day on the team.
fn shown(all: &[Worker], first: impl Fn(u64) -> Option<u64>) -> Vec<Value> {
    all.iter()
        .take(SHOWN)
        .map(|w| {
            json!({"name": w.name, "gpu": w.gpu, "credit": w.credit,
                "credit_hour": (w.credit_hour * 10.0).round() / 10.0, "last_seen": w.last_seen,
                "first_seen": first(w.host).map(|d| d * 86_400)})
        })
        .collect()
}

/// The days of the pool's file: host id to (first, last) UTC day on the team. What does not read is left out;
/// a file over `MAX_FILE` or of another team is not read at all.
fn read_days(file: &Path) -> HashMap<u64, (u64, u64)> {
    if std::fs::metadata(file).map_or(true, |m| m.len() > MAX_FILE) {
        return HashMap::new();
    }
    let v = std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(|v| v.get("team").is_none_or(|t| t.as_u64() == Some(TEAM)));
    let Some(hosts) = v.as_ref().and_then(|v| v.get("hosts")).and_then(Value::as_object) else {
        return HashMap::new();
    };
    hosts
        .iter()
        .filter_map(|(k, d)| {
            let (f, l) = (d.get(0)?.as_u64()?, d.get(1)?.as_u64()?);
            (f <= l && d.as_array()?.len() == 2).then_some((k.parse::<u64>().ok()?, (f, l)))
        })
        .take(4 * KEPT)
        .collect()
}

/// Forgets hosts gone more than `GONE_DAYS`, marks `hosts` seen on `day` (one that was forgotten counts
/// afresh), and keeps at most `KEPT` (the most recently seen, then the longest on the team). No first day is ever after `day`, so a clock that once ran
/// ahead heals at the next right read. When `day` is more than `GONE_DAYS` past every kept day (a month without
/// a read, or a clock far ahead) nobody is forgotten at that read. Above `KEPT` team hosts the newest ones
/// are not kept and read "today" each day.
fn mark(days: &mut HashMap<u64, (u64, u64)>, hosts: &[u64], day: u64) {
    let newest = days.values().map(|d| d.1).max();
    if newest.is_some_and(|n| n.saturating_add(GONE_DAYS) >= day) {
        days.retain(|_, (_, last)| last.saturating_add(GONE_DAYS) >= day);
    }
    for h in hosts {
        let d = days.entry(*h).or_insert((day, day));
        (d.0, d.1) = (d.0.min(day), d.1.max(day));
    }
    if days.len() > KEPT {
        let mut all: Vec<_> = days.drain().collect();
        all.sort_by(|a, b| b.1 .1.cmp(&a.1 .1).then(a.1 .0.cmp(&b.1 .0)).then(a.0.cmp(&b.0)));
        all.truncate(KEPT);
        days.extend(all);
    }
}

#[derive(Default)]
struct Inner {
    source: Option<Source>,
    file: Option<PathBuf>,
    days: HashMap<u64, (u64, u64)>, // team host id -> (first, last) UTC day the pool saw it on the team
    tried: Option<u64>,
    good: bool,
    busy: bool,
    last: Option<(u64, Vec<Value>, usize)>, // time of the read, the listed workers, the team's hosts
}

/// The pool's knowledge of the team's workers. Off (always "not ready", nothing fetched) until `watch`.
#[derive(Default)]
pub struct ScienceStats {
    inner: Mutex<Inner>,
}

impl ScienceStats {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Turns the reading on: the statistics site, and the pool's folder where the hosts' days are kept.
    pub fn watch(&self, source: Source, dir: &Path) {
        let file = dir.join(FILE);
        let days = read_days(&file);
        let mut g = self.lock();
        (g.source, g.file, g.days) = (Some(source), Some(file), days);
    }

    /// The source to read now, when a read is due and none runs; the caller reads it and calls `done`.
    pub fn due(&self, now: u64) -> Option<Source> {
        let mut g = self.lock();
        let wait = if g.good { KEEP } else { RETRY };
        if g.busy || g.tried.is_some_and(|t| now >= t && now - t < wait) {
            return None;
        }
        let s = g.source.clone()?;
        (g.busy, g.tried) = (true, Some(now));
        Some(s)
    }

    /// The end of a read: a good one marks its hosts seen today, replaces the answer and writes the hosts'
    /// days down; a failed one keeps the last answer.
    pub fn done(&self, now: u64, got: Option<Found>) {
        let mut g = self.lock();
        (g.busy, g.good) = (false, got.is_some());
        let Some(f) = got else { return };
        let day = now / 86_400;
        mark(&mut g.days, &f.hosts, day);
        let list = shown(&f.top, |h| g.days.get(&h).map(|d| d.0));
        g.last = Some((now, list, f.count));
        let Some(file) = g.file.clone() else { return };
        let hosts: Map<String, Value> = g.days.iter().map(|(h, d)| (h.to_string(), json!([d.0, d.1]))).collect();
        let text = json!({"team": TEAM, "hosts": hosts}).to_string();
        drop(g); // the file is written outside the lock: an answer never waits for the disk
        let tmp = file.with_extension("tmp");
        let written = std::fs::File::create(&tmp)
            .and_then(|mut w| std::io::Write::write_all(&mut w, text.as_bytes()).and_then(|_| w.sync_all()))
            .and_then(|_| std::fs::rename(&tmp, &file));
        if written.is_err() {
            crate::net::guard::log::warn("the pool could not write the days of its science workers");
        }
    }

    /// The answer of `GET /pool/science`.
    pub fn answer(&self, now: u64) -> Value {
        match &self.lock().last {
            None => json!({"ok": true, "team": TEAM, "ready": false}),
            Some((t, list, n)) => {
                json!({"ok": true, "team": TEAM, "ready": true, "time": now, "updated": t, "workers": list, "count": n})
            }
        }
    }
}

/// One read of the two statistics files. None for any failure (logged in words).
pub fn read(source: &Source, now: u64, lim: &crate::net::limits::NetLimits) -> Option<Found> {
    let (scheme, host, port) = source;
    let get = |path: &str| match crate::net::client::fetch_bytes(scheme, host, *port, path, MAX_PACKED, lim) {
        Ok((200, body, _)) => gunzip(&body, MAX_XML),
        _ => None,
    };
    // only the team's users and their names are kept; the user file is dropped before the host file is fetched
    let users = get("/stats/user.gz").and_then(|u| team_users(&u, TEAM));
    let got = users.and_then(|u| get("/stats/host.gz").and_then(|h| top_workers(&u, &h, now)));
    if got.is_none() {
        crate::net::guard::log::warn("the science statistics could not be read; the pool keeps what it has");
    }
    got
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 2_000_000_000;
    const DAY: u64 = NOW / 86_400;

    fn users() -> Vec<u8> {
        b"<users>\n<user><id>1</id><name>a &amp; b [goose:abcdefghijklmnop]</name><teamid>79</teamid></user>\n\
<user><id>2</id><name>other team</name><teamid>5</teamid></user>\n<user><id>3</id></user>\n\
<user><id>4</id><teamid>79</teamid></user>\n<user><name>no id</name><teamid>79</teamid></user>\n</users>"
            .to_vec()
    }

    fn host(id: u64, user: u64, total: &str, avg: &str, at: u64, extra: &str) -> String {
        format!(
            "<host><id>{id}</id><userid>{user}</userid><total_credit>{total}</total_credit>\
<expavg_credit>{avg}</expavg_credit><expavg_time>{at}</expavg_time>{extra}</host>\n"
        )
    }

    fn misc(model: &str) -> String {
        format!("<misc><![CDATA[{{\"gpus\":[{{\"model\":\"{model}\"}},{{\"model\":\"second\"}}]}}]]></misc><rpc_time>1999999000.5</rpc_time>")
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("goose-science-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn src() -> Source {
        ("http".into(), "127.0.0.1".into(), 9)
    }

    #[test]
    fn hosts_join_their_user_and_other_teams_are_left_out() {
        let h = format!(
            "<hosts>{}{}{}{}{}</hosts>",
            host(10, 1, "1234.6", "240", NOW, &misc("GeForce RTX 2080 Ti")),
            host(11, 2, "5", "999", NOW, ""),
            host(12, 3, "5", "999", NOW, ""),
            host(13, 4, "7", "48", NOW, ""),
            host(14, 9, "5", "999", NOW, "")
        );
        let f = workers(&users(), h.as_bytes(), TEAM, NOW).unwrap();
        let w = &f.top;
        assert_eq!((w.len(), f.count, f.hosts.clone()), (2, 2, vec![10, 13]));
        assert_eq!((w[0].credit, w[0].credit_hour), (1234, 10.0));
        assert_eq!(w[0].gpu.as_deref(), Some("GeForce RTX 2080 Ti"));
        assert_eq!(w[0].name.as_deref(), Some("a & b"), "the link code is taken out");
        assert_eq!(w[0].last_seen, Some(1_999_987_200), "rounded down to the UTC day");
        // missing rpc_time, misc and name are null
        assert_eq!((w[1].last_seen, w[1].gpu.clone(), w[1].name.clone(), w[1].credit_hour), (None, None, None, 2.0));
    }

    #[test]
    fn names_are_read_back_cleaned_and_bounded() {
        let n = |s: &str| clean_name(s);
        assert_eq!(n("goosey").as_deref(), Some("goosey"));
        assert_eq!(n("  goose   \t lord\n ").as_deref(), Some("goose lord"));
        assert_eq!(n("[goose:abcdefghijklmnop]"), None, "only the code: nothing left");
        assert_eq!(n("Ann [GOOSE:ABCDEFGHIJKLMNOP] Lee").as_deref(), Some("Ann Lee"), "any case");
        assert_eq!(n("[goose:aaaaaaaaaaaaaaaa]x[goose:bbbbbbbbbbbbbbbb]").as_deref(), Some("x"), "every code");
        assert_eq!(n("bob [goose:never closed").as_deref(), Some("bob"), "an open code goes to the end");
        assert_eq!(n("&lt;b&gt;hi&lt;/b&gt; &quot;x&quot; &apos;y&apos;").as_deref(), Some("<b>hi</b> \"x\" 'y'"));
        assert_eq!(n("caf&#233; &#x1F986;").as_deref(), Some("café 🦆"));
        assert_eq!(n("a &bogus; &#xD800; & b").as_deref(), Some("a &bogus; &#xD800; & b"), "what is no entity stays");
        assert_eq!(n("[goose&#58;abcdefghijklmnop] z").as_deref(), Some("z"), "a code written with an entity too");
        // an invisible character or spacing inside the code cannot hide it
        assert_eq!(n("[go\u{200B}ose:abcdefghijklmnop] bob").as_deref(), Some("bob"));
        assert_eq!(n("[go&#x200B;ose:abcdefghijklmnop]"), None);
        assert_eq!(n("[go\tose:abcdefghijklmnop]").as_deref(), Some("[go ose:abcdefghijklmnop]"), "no code left");
        assert_eq!(n("x [goose\u{FF1A}abcdefghijklmnop] y").as_deref(), Some("x y"), "any separator");
        assert_eq!(n("goose\tlord").as_deref(), Some("goose lord"), "a tab is a space");
        assert_eq!(n("[GOOSECOIN] Bob").as_deref(), Some("[GOOSECOIN] Bob"), "a team tag is no code");
        assert_eq!(n("[Goosefan99").as_deref(), Some("[Goosefan99"));
        assert_eq!(n("[goosey] [goose:abcdefghijklmnop]").as_deref(), Some("[goosey]"));
        assert_eq!(n("[goose").as_deref(), None, "a bare start at the end is taken out");
        assert_eq!(n("a\nb\r\nc").as_deref(), Some("a b c"));
        assert_eq!(n("&#+65;&#x+41;&#;&#x;").as_deref(), Some("&#+65;&#x+41;&#;&#x;"), "no sign, no empty number");
        assert_eq!(n("ev\u{202E}il\u{200B} \u{FEFF}one\u{7}").as_deref(), Some("evil one"), "invisible characters go");
        assert_eq!(n("&#8238;x").as_deref(), Some("x"));
        assert_eq!(n("\u{200B}\u{3164}"), None);
        assert_eq!(n(&"é".repeat(90)).map(|s| s.chars().count()), Some(40));
        assert_eq!(n(&format!("{} x", "a".repeat(39))).as_deref(), Some("a".repeat(39).as_str()), "no space at the end");
        assert_eq!(n("<![CDATA[cd [goose:abcdefghijklmnop]]]>").as_deref(), Some("cd"));
        assert_eq!(n(&"x".repeat(100_000)).map(|s| s.len()), Some(40));
        // a name that was written with the code inside a long run is still bounded and code-free
        let long = format!("{}[goose:abcdefghijklmnop]", "y ".repeat(10));
        assert!(!n(&long).unwrap().contains("goose"));
    }

    #[test]
    fn the_recent_average_decays_by_a_half_every_seven_days() {
        assert_eq!(per_hour(240.0, NOW as f64, NOW), 10.0);
        let week = 7 * 86_400;
        assert!((per_hour(240.0, (NOW - week) as f64, NOW) - 5.0).abs() < 1e-9);
        assert!((per_hour(240.0, (NOW - 2 * week) as f64, NOW) - 2.5).abs() < 1e-9);
        assert_eq!(
            per_hour(240.0, (NOW + 5000) as f64, NOW),
            10.0,
            "a future stamp is not decayed"
        );
        assert_eq!(per_hour(-5.0, NOW as f64, NOW), 0.0);
        assert_eq!(per_hour(f64::NAN, NOW as f64, NOW), 0.0);
        let h = host(1, 1, "1", "240", NOW - 7 * 86_400, "");
        let f = workers(&users(), format!("<hosts>{h}</hosts>").as_bytes(), TEAM, NOW).unwrap();
        assert_eq!(f.top[0].credit_hour, 5.0);
    }

    #[test]
    fn workers_are_sorted_fastest_first_and_the_answer_lists_100() {
        let mut h = String::from("<hosts>");
        for i in 0..150u64 {
            h += &host(i + 1, 1, "10", &format!("{}", (i % 50) * 24 + 24), NOW, "");
        }
        h += "</hosts>";
        let w = workers(&users(), h.as_bytes(), TEAM, NOW).unwrap();
        assert!(w.top.windows(2).all(|p| p[0].credit_hour >= p[1].credit_hour));
        assert_eq!((w.top.len(), w.count, w.hosts.len(), w.top[0].credit_hour), (100, 150, 150, 50.0));
        let dir = folder("sorted");
        let s = ScienceStats::default();
        assert_eq!(s.answer(7), json!({"ok": true, "team": 79, "ready": false}));
        assert_eq!(s.due(5), None, "off until watched");
        s.watch(src(), &dir);
        assert!(s.due(100).is_some() && s.due(101).is_none(), "one read at a time");
        s.done(102, None);
        assert_eq!(s.answer(7)["ready"], json!(false));
        assert!(s.due(100 + RETRY - 1).is_none() && s.due(100 + RETRY).is_some());
        s.done(NOW, Some(w));
        let a = s.answer(7);
        assert_eq!(
            (a["ready"].clone(), a["updated"].clone(), a["count"].clone()),
            (json!(true), json!(NOW), json!(150))
        );
        assert_eq!(a["workers"].as_array().unwrap().len(), 100);
        assert_eq!(a["workers"][0]["credit_hour"], json!(50.0));
        assert_eq!(a["workers"][0]["name"], json!("a & b"));
        assert_eq!(a["workers"][0]["first_seen"], json!(DAY * 86_400));
        assert_eq!(a["time"], json!(7));
        let mut keys: Vec<&str> = a["workers"][0].as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["credit", "credit_hour", "first_seen", "gpu", "last_seen", "name"], "no id is served");
        // a failed read keeps what the pool has
        assert!(s.due(NOW + KEEP).is_some());
        s.done(NOW + KEEP, None);
        assert_eq!(s.answer(7)["count"], json!(150));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_day_on_the_team_is_kept_across_restarts() {
        let dir = folder("days");
        let users = users();
        let at = |hosts: &[(u64, &str)], now: u64| {
            let h: String = hosts.iter().map(|(id, avg)| host(*id, 1, "10", avg, now, "")).collect();
            workers(&users, format!("<hosts>{h}</hosts>").as_bytes(), TEAM, now).unwrap()
        };
        let first = |s: &ScienceStats, i: usize| s.answer(0)["workers"][i]["first_seen"].as_u64();
        let s = ScienceStats::default();
        s.watch(src(), &dir);
        s.done(NOW, Some(at(&[(10, "48")], NOW)));
        assert_eq!(first(&s, 0), Some(DAY * 86_400));
        // three days later host 10 is still there and host 11 is new; the pool restarts in between
        let later = NOW + 3 * 86_400;
        let again = ScienceStats::default();
        again.watch(src(), &dir);
        again.done(later, Some(at(&[(10, "48"), (11, "24")], later)));
        assert_eq!((first(&again, 0), first(&again, 1)), (Some(DAY * 86_400), Some((DAY + 3) * 86_400)));
        // the file holds host ids and days only, never a name
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!text.contains("a & b") && text.contains("\"10\""));
        // a clock a day behind the first day does not move it into the future
        let back = ScienceStats::default();
        back.watch(src(), &dir);
        back.done(NOW - 86_400, Some(at(&[(10, "48")], NOW - 86_400)));
        assert_eq!(first(&back, 0), Some((DAY - 1) * 86_400), "never a first day after the day it reads now");
        // gone more than 30 days: forgotten, and back later it counts from that day
        let much = NOW + 40 * 86_400;
        let s2 = ScienceStats::default();
        s2.watch(src(), &dir);
        s2.done(much, Some(at(&[(11, "24")], much)));
        s2.done(much + 86_400, Some(at(&[(10, "48"), (11, "24")], much + 86_400)));
        assert_eq!(first(&s2, 0), Some((DAY + 41) * 86_400));
        assert_eq!(first(&s2, 1), Some((DAY + 3) * 86_400));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_clock_far_ahead_forgets_nobody_and_heals() {
        let mut days = HashMap::from([(1, (100, 110)), (2, (105, 110))]);
        mark(&mut days, &[3], 500); // one read with the clock far ahead: host 1 and 2 are absent from it
        assert_eq!(days, HashMap::from([(1, (100, 110)), (2, (105, 110)), (3, (500, 500))]));
        mark(&mut days, &[1, 2, 3], 111); // the clock is right again
        assert_eq!((days[&1], days[&2], days[&3]), ((100, 111), (105, 111), (111, 500)));
        // a pool that read nothing for two months forgets nobody at its first read, then as usual
        let mut days = HashMap::from([(1, (100, 110)), (2, (100, 110))]);
        mark(&mut days, &[1], 170);
        assert_eq!(days.len(), 2);
        mark(&mut days, &[1], 171);
        assert_eq!(days, HashMap::from([(1, (100, 171))]));
    }

    #[test]
    fn a_damaged_days_file_is_read_for_what_it_holds_and_the_file_is_bounded() {
        let dir = folder("damaged");
        std::fs::write(dir.join(FILE), "not json").unwrap();
        assert!(read_days(&dir.join(FILE)).is_empty());
        let bad = json!({"hosts": {"1": [5, 9], "2": [9, 5], "x": [1, 1], "3": [1], "4": "no", "5": [1, 2, 3], "6": [-1, 2]}});
        std::fs::write(dir.join(FILE), bad.to_string()).unwrap();
        assert_eq!(read_days(&dir.join(FILE)), HashMap::from([(1, (5, 9))]));
        assert!(read_days(&dir.join("missing.json")).is_empty());
        std::fs::write(dir.join(FILE), json!({"team": 5, "hosts": {"1": [5, 9]}}).to_string()).unwrap();
        assert!(read_days(&dir.join(FILE)).is_empty(), "another team's file");
        let big = format!("{{\"hosts\": {{\"1\": [5, 9]}}, \"pad\": \"{}\"}}", "x".repeat(MAX_FILE as usize));
        std::fs::write(dir.join(FILE), big).unwrap();
        assert!(read_days(&dir.join(FILE)).is_empty(), "a file over 8 MiB is not read");
        // at most KEPT hosts: the ones seen most recently stay
        let mut days: HashMap<u64, (u64, u64)> = (0..KEPT as u64 + 10).map(|h| (h, (100, 100))).collect();
        mark(&mut days, &[7, 8], 101);
        assert_eq!(days.len(), KEPT);
        assert_eq!((days[&7], days[&8]), ((100, 101), (100, 101)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn card_names_are_cleaned() {
        let g = |m: &str| {
            gpu(&format!(
                "<misc><![CDATA[{{\"gpus\":[{{\"model\":\"{m}\"}}]}}]]></misc>"
            ))
        };
        assert_eq!(
            g("AMD Radeon RX 6800 (XT) 16/8").as_deref(),
            Some("AMD Radeon RX 6800 (XT) 16/8")
        );
        assert_eq!(g("Bad <b>name</b>"), None);
        assert_eq!(g("tab\\there"), None);
        assert_eq!(g(""), None);
        assert_eq!(g(&"x".repeat(80)).map(|s| s.len()), Some(48));
        assert_eq!(gpu("<misc><![CDATA[{\"gpus\":[]}]]></misc>"), None);
        assert_eq!(gpu("<misc><![CDATA[not json]]></misc>"), None);
        assert_eq!(gpu("<misc><![CDATA[{\"gpus\":[{\"model\":5}]}]]></misc>"), None);
        assert_eq!(gpu("<id>1</id>"), None);
    }

    #[test]
    fn damaged_input_gives_none() {
        let h = format!("<hosts>{}</hosts>", host(1, 1, "1", "1", NOW, ""));
        assert!(workers(&users(), h.as_bytes(), TEAM, NOW).is_some());
        assert_eq!(workers(b"", h.as_bytes(), TEAM, NOW), None);
        assert_eq!(workers(b"<html>no</html>", h.as_bytes(), TEAM, NOW), None);
        assert_eq!(workers(&users(), b"", TEAM, NOW), None);
        assert_eq!(
            workers(&users(), b"<hosts><host><id>x</id></host></hosts>", TEAM, NOW),
            None
        );
        assert_eq!(workers(&users(), &[0xff, 0xfe, b'<', b'h'], TEAM, NOW), None);
        // an entry that does not read is skipped; a team nobody is on is an empty list, not a failure
        let part = format!("<hosts><host><id>5</id></host>{}", host(2, 1, "1", "x", NOW, ""));
        assert_eq!(workers(&users(), part.as_bytes(), TEAM, NOW).unwrap().count, 1);
        let none = workers(&users(), h.as_bytes(), 1234, NOW).unwrap();
        assert_eq!((none.top.len(), none.count, none.hosts.len()), (0, 0, 0));
    }
}
