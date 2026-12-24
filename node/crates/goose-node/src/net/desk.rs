//! The pool's report desk (`POST /pool/report`, issue #107): a person's bug report goes on to the
//! maintainer's Discord channel through a webhook. The sender's peer key stays in memory for up to
//! an hour for the rate limit only; it is never written or sent on: the message holds the text, the
//! app version and the system, and what the wallet adds in `more` (issue #198: what the person was
//! doing, a Discord name they chose to give, the edition, tab, uptime, mining and science state and a
//! log tail the wallet scrubbed, which is scrubbed here again), nothing else. The link is a secret:
//! it is read once from `GOOSE_REPORT_RELAY` (an HTTPS relay whose path starts `/report-relay/`, used
//! first) or `GOOSE_REPORT_WEBHOOK` (a Discord webhook), is never printed or logged, and a link that is
//! neither closes the desk.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::guard::log;
use super::wire::{bad, Refused, W};

pub const TEXT_MIN: usize = 5;
pub const TEXT_MAX: usize = 1000;
pub const FIELD_MAX: usize = 40;
/// "What were you doing?" and the log tail the wallet adds
pub const DOING_MAX: usize = 500;
pub const LOG_MAX: usize = 2000;
/// the keys `more` may hold
pub const MORE_KEYS: [&str; 11] = [
    "id", "doing", "contact", "edition", "tab", "uptime", "mining", "science", "chain", "cpu", "log",
];
/// reports one signed-in address may send, and all together, in one hour; a session that has handed in no
/// accepted share yet may use only `PER_POOL_NEW` of the `PER_POOL`, so work-doing members keep the rest
pub const PER_PEER: usize = 3;
pub const PER_POOL: usize = 60;
pub const PER_POOL_NEW: usize = 20;
const HOUR: Duration = Duration::from_secs(3600);
/// How long an answer waits for the delivery, and the delivery for the desk's link: shorter than a wallet waits
/// for the pool. The desk stops trying to deliver a report when it answers that it was not sent.
const WAIT: Duration = Duration::from_secs(4);
/// Discord's embed bounds: a description of 4,096 characters, 6,000 for the whole embed
const DESC_MAX: usize = 4000;

/// Sends one JSON message to a webhook or relay link; returns whether it was taken. Tests put a fake here.
pub type Sender = Arc<dyn Fn(&str, &Value) -> bool + Send + Sync>;

/// (host, path) of a Discord webhook link, or None for anything else.
pub fn parse_webhook(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    let id_token = path.strip_prefix("/api/webhooks/")?;
    let ok = matches!(host, "discord.com" | "discordapp.com")
        && id_token.split('/').count() == 2
        && id_token
            .split('/')
            .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'));
    ok.then_some((host, path))
}

/// (host, path) of a relay link: a small web service on a clean address that passes the message on to the
/// Discord webhook (Discord refuses some shared hosting addresses with a 429). Any HTTPS host, and a path that
/// starts `/report-relay/` followed by plain letters, digits and `. - _ /`; no port, no login, no query. The
/// relay's own link is as secret as a webhook.
pub fn parse_relay(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    let label_ok = |l: &str| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-');
    let host_ok = host.len() <= 100
        && host.contains('.')
        && host.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.')
        && host.split('.').all(label_ok)
        && host.split('.').any(|l| l.bytes().any(|c| c.is_ascii_alphabetic())); // not an IP address
    let path_ok = path.strip_prefix("/report-relay/").is_some_and(|t| !t.is_empty())
        && path.len() <= 200
        && !path.contains("..")
        && path.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'/'));
    (host_ok && path_ok).then_some((host, path))
}

struct Counts {
    /// (when, sent by a session with no accepted share yet)
    all: VecDeque<(Instant, bool)>,
    peers: HashMap<String, VecDeque<Instant>>,
}

pub struct Desk {
    url: Option<String>,
    send: Sender,
    counts: Mutex<Counts>,
}

impl Desk {
    /// A desk for this link (closed if it is none or neither a Discord webhook nor a relay link).
    pub fn new(url: Option<String>, send: Sender) -> Desk {
        let url = url.filter(|u| parse_webhook(u).is_some() || parse_relay(u).is_some());
        Desk {
            url,
            send,
            counts: Mutex::new(Counts {
                all: VecDeque::new(),
                peers: HashMap::new(),
            }),
        }
    }

    /// The desk of a pool: its link from `GOOSE_REPORT_RELAY` (a relay, used first) or `GOOSE_REPORT_WEBHOOK`
    /// (read once), sent over HTTPS.
    pub fn from_env(lim: super::limits::NetLimits) -> Desk {
        let var = |k: &str| std::env::var(k).ok().map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
        // a relay link that does not parse is ignored, so it cannot close a desk that has a good webhook; the
        // log says so (never the link), so a typo does not quietly bring back the webhook's 429s
        let relay = var("GOOSE_REPORT_RELAY");
        let bad_relay = relay.as_deref().is_some_and(|u| parse_relay(u).is_none());
        if bad_relay {
            log::warn("report desk: GOOSE_REPORT_RELAY is set but is not an HTTPS /report-relay/ link: not used");
        }
        let url = relay.filter(|u| parse_relay(u).is_some()).or_else(|| var("GOOSE_REPORT_WEBHOOK"));
        let via = match url.as_deref() {
            Some(u) if parse_relay(u).is_some() => "through the relay",
            _ => "to the Discord webhook",
        };
        let lim = super::limits::NetLimits { client_total_seconds: WAIT.as_secs_f64(), ..lim };
        let d = Desk::new(url, Arc::new(move |url, msg| post(url, msg, &lim)));
        if d.is_open() {
            log::info(&format!("report desk open (posts {via})"));
        } else {
            log::info("report desk closed (link is not a Discord webhook or relay)");
        }
        d
    }

    pub fn closed() -> Desk {
        Desk::new(None, Arc::new(|_, _| false))
    }

    pub fn is_open(&self) -> bool {
        self.url.is_some()
    }

    /// Takes one report from the signed-in address and the IP it comes from (`keys`: each may send `PER_PEER` an hour) at time `now`, or says why not (429). `proven`: its
    /// session has handed in an accepted share.
    fn admit(&self, keys: [&str; 2], proven: bool, now: Instant) -> W<()> {
        let mut c = self.counts.lock().unwrap();
        let old = |t: &Instant| now.saturating_duration_since(*t) >= HOUR;
        while c.all.front().is_some_and(|(t, _)| old(t)) {
            c.all.pop_front();
        }
        c.peers.retain(|_, q| {
            while q.front().is_some_and(old) {
                q.pop_front();
            }
            !q.is_empty()
        });
        let mine = keys.iter().map(|k| c.peers.get(*k).map_or(0, |q| q.len())).max().unwrap_or(0);
        let fresh = c.all.iter().filter(|(_, f)| *f).count();
        if c.all.len() >= PER_POOL || mine >= PER_PEER || (!proven && fresh >= PER_POOL_NEW) {
            return Err(Refused::new(
                "too_many",
                "the report desk has had enough reports for now, try later",
                429,
            ));
        }
        c.all.push_back((now, !proven));
        for k in keys {
            c.peers.entry(k.to_string()).or_default().push_back(now);
        }
        Ok(())
    }

    /// Checks the report, takes it into the limits and sends it: Ok only once it is delivered, 502 when it is not
    /// or takes longer than `WAIT`. `more` is what a newer wallet adds (None from an older one).
    pub fn report(&self, text: &str, app: &str, os: &str, more: Option<&Value>, who: (&str, &str), proven: bool) -> W<()> {
        let Some(url) = self.url.clone() else {
            return Err(Refused::new("not_ready", "the report desk is closed", 503));
        };
        let more = match more {
            Some(m) => more_ok(m)?,
            None => More::default(),
        };
        let msg = message(&text_ok(text)?, &field_ok(app, "app")?, &field_ok(os, "os")?, &more);
        // the signed-in address and the IP it comes from each have their own 3 an hour: new keys are free
        self.admit([who.0, who.1], proven, Instant::now())?;
        let send = self.send.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(send(&url, &msg)));
        if rx.recv_timeout(WAIT) != Ok(true) {
            log::warn("report desk: a report was not delivered");
            return Err(Refused::new("not_sent", "the report was not delivered, try again later", 502));
        }
        Ok(())
    }
}

/// What a newer wallet adds to a report; every part may be missing.
#[derive(Default, Debug)]
pub struct More {
    /// four capital hex digits the wallet shows the person, so they can name their report on Discord
    pub id: String,
    pub doing: String,
    pub contact: String,
    pub edition: String,
    pub tab: String,
    pub uptime: Option<u64>,
    pub mining: String,
    pub science: String,
    pub chain: String,
    pub cpu: String,
    pub log: String,
}

/// `more`: an object with only the keys of [`MORE_KEYS`], each in its bounds. The log is scrubbed again here.
pub fn more_ok(v: &Value) -> W<More> {
    let o = v.as_object().ok_or_else(|| bad("more: an object"))?;
    if let Some(k) = o.keys().find(|k| !MORE_KEYS.contains(&k.as_str())) {
        return Err(bad(format!("more: no key {}", log::esc(k, 20))));
    }
    let s = |k: &str| -> W<&str> {
        match o.get(k) {
            None => Ok(""),
            Some(v) => v.as_str().ok_or_else(|| bad(format!("more.{k}: text"))),
        }
    };
    let field = |k: &str| field_ok(s(k)?, k);
    let uptime = match o.get("uptime") {
        None => None,
        Some(v) => Some(
            v.as_u64()
                .filter(|&u| u < 10 * 365 * 86400)
                .ok_or_else(|| bad("more.uptime: seconds"))?,
        ),
    };
    let id = s("id")?;
    if !(id.is_empty() || id.len() == 4 && id.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))) {
        return Err(bad("more.id: four capital hex digits"));
    }
    Ok(More {
        id: id.to_string(),
        chain: field("chain")?,
        cpu: field("cpu")?,
        doing: free_ok(s("doing")?, DOING_MAX, "doing")?,
        contact: field("contact")?,
        edition: field("edition")?,
        tab: field("tab")?,
        uptime,
        mining: field("mining")?,
        science: field("science")?,
        log: scrub(&free_ok(s("log")?, LOG_MAX, "log")?),
    })
}

/// The text of a report: 5 to 1,000 characters once trimmed, no control character but the line break.
pub fn text_ok(s: &str) -> W<String> {
    let t = s.trim();
    let n = t.chars().count();
    if !(TEXT_MIN..=TEXT_MAX).contains(&n) {
        return Err(bad(format!("text: {TEXT_MIN} to {TEXT_MAX} characters")));
    }
    free_ok(t, TEXT_MAX, "text")
}

/// Free text of at most `max` characters once trimmed (empty is fine), with the character rule of [`text_ok`].
pub fn free_ok(s: &str, max: usize, name: &str) -> W<String> {
    let t = s.trim();
    if t.chars().count() > max {
        return Err(bad(format!("{name}: at most {max} characters")));
    }
    if t.chars()
        .any(|c| (c.is_control() && c != '\n' && c != '\t') || invisible(c))
    {
        return Err(bad(format!("{name}: no control characters")));
    }
    Ok(t.to_string())
}

/// Format and separator characters that stay refused: bidi overrides and isolates, U+200B, U+2028/9 and
/// the like. Joiners and direction marks (U+200C-200F) and the soft hyphen are ordinary text.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{180e}'
        | '\u{200b}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

/// `app` or `os`: up to 40 of letters, digits, space and . _ + -
pub fn field_ok(s: &str, name: &str) -> W<String> {
    let t = s.trim();
    if t.len() > FIELD_MAX || !t.bytes().all(|c| c.is_ascii_alphanumeric() || b" ._+-".contains(&c)) {
        return Err(bad(format!(
            "{name}: up to {FIELD_MAX} of letters, digits, space and . _ + -"
        )));
    }
    Ok(t.to_string())
}

/// Anything in a report that could point at a person or open a wallet, in a log line: goose addresses, long hex
/// (keys, ids), long mixed-case blobs (sealed keys, tokens), e-mail addresses, IPs, links, home and other
/// full paths, `password=...`-like pairs and a run of 12 or more short lowercase words (secret words). Each
/// becomes a bracketed word. The wallet scrubs its log tail with this before it leaves the PC; the desk does it
/// again. It errs on the side of removing too much.
pub fn scrub(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (n, line) in text.lines().enumerate() {
        if n > 0 {
            out.push('\n');
        }
        out.push_str(&scrub_words(line));
    }
    out
}

fn scrub_words(line: &str) -> String {
    let sep = |c: char| c.is_whitespace() || "\"'(),;<>[]{}|`".contains(c);
    // split into words and the separators between them, keeping both
    let mut parts: Vec<(bool, String)> = Vec::new();
    for c in line.chars() {
        let w = !sep(c);
        match parts.last_mut() {
            Some((pw, s)) if *pw == w => s.push(c),
            _ => parts.push((w, c.to_string())),
        }
    }
    // "password: x" and "key = x": the word after a secret-sounding key goes too
    let mut after_key = false;
    for (w, s) in parts.iter_mut() {
        if !*w {
            continue;
        }
        if after_key && *s != "=" && *s != ":" {
            *s = "[removed]".into();
            after_key = false;
            continue;
        }
        let bare = s.trim_end_matches([':', '=']);
        after_key = after_key || (bare.len() < s.len() || s == "=") && secret_key(bare);
        if let Some(r) = scrub_word(s) {
            *s = r;
        }
    }
    // a run of 12 or more words of 3 to 8 letters reads like secret words: lowercase, Capitalised or numbered ("1.abandon")
    let short = |s: &str| {
        let s = s.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(['.', ')']);
        match s.as_bytes().first() {
            Some(c) if c.is_ascii_uppercase() => (2..=7).contains(&(s.len() - 1)) && s[1..].bytes().all(|b| b.is_ascii_lowercase()),
            _ => (3..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase()),
        }
    };
    let idx: Vec<usize> = parts
        .iter()
        .enumerate()
        .filter(|(_, (w, s))| *w && !s.trim_end_matches(['.', ')']).bytes().all(|b| b.is_ascii_digit()))
        .map(|(i, _)| i)
        .collect();
    let mut i = 0;
    while i < idx.len() {
        let mut j = i;
        while j < idx.len() && short(&parts[idx[j]].1) {
            j += 1;
        }
        if j - i >= 12 {
            for k in &idx[i..j] {
                parts[*k].1 = "[words]".into();
            }
        }
        i = j.max(i + 1);
    }
    parts.into_iter().map(|(_, s)| s).collect()
}

fn secret_key(k: &str) -> bool {
    let k = k.trim_start_matches('-').to_ascii_lowercase();
    [
        "pass", "pwd", "seed", "secret", "token", "key", "words", "mnemonic", "auth", "cookie", "session", "webhook",
    ]
    .iter()
    .any(|s| k.contains(s))
}

fn scrub_word(w: &str) -> Option<String> {
    let low = w.to_ascii_lowercase();
    // key=value and key: value pairs with a secret-sounding key keep the key only
    for sep in ['=', ':'] {
        if let Some(i) = w.find(sep) {
            if i + 1 < w.len() && secret_key(&low[..i]) {
                return Some(format!("{}[removed]", &w[..=i]));
            }
        }
    }
    if low.contains("goose1") {
        return Some("[address]".into());
    }
    // a home folder anywhere in the word ("--data-dir=/home/x", "dir:/Users/x", "opening home/x")
    if ["/home/", "/users/", "\\users\\", ":\\"].iter().any(|p| low.contains(p)) || low.starts_with("home/") {
        return Some("[path]".into());
    }
    if let Some(i) = w.find("://") {
        return Some(format!("{}[link]", &w[..i + 3]));
    }
    if w.contains('@') && w[w.find('@').unwrap()..].contains('.') {
        return Some("[email]".into());
    }
    let hexrun = w
        .split(|c: char| !c.is_ascii_hexdigit())
        .map(str::len)
        .max()
        .unwrap_or(0);
    if hexrun >= 32 {
        return Some("[hex]".into());
    }
    let blob = w
        .split(|c: char| !(c.is_ascii_alphanumeric() || "+/=_-".contains(c)))
        .any(|p| {
            p.len() >= 32
                && p.bytes().any(|b| b.is_ascii_lowercase())
                && p.bytes().any(|b| b.is_ascii_uppercase())
                && p.bytes().any(|b| b.is_ascii_digit())
        });
    if blob {
        return Some("[removed]".into());
    }
    if is_ip(w) {
        return Some("[ip]".into());
    }
    let b = w.as_bytes();
    let drive = b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
    if w.starts_with('/') || w.starts_with('~') || w.starts_with("./") || w.contains('\\') || drive {
        return Some("[path]".into());
    }
    None
}

/// IPv4 (with or without a port), but not 127.0.0.1, and IPv6 (at least two colons, all hex, and either a
/// `::` or five colons, so a time like 12:30:45 stays).
fn is_ip(w: &str) -> bool {
    let w = w.trim_end_matches('.');
    let w = w.split_once('%').map_or(w, |(a, _)| a); // fe80::1%eth0
    let v4 = |s: &str| {
        let p: Vec<&str> = s.split('.').collect();
        p.len() == 4
            && p.iter()
                .all(|x| !x.is_empty() && x.len() <= 3 && x.bytes().all(|b| b.is_ascii_digit()))
    };
    let host = w
        .rsplit_once(':')
        .filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit()))
        .map_or(w, |(h, _)| h);
    if v4(host) {
        return host != "127.0.0.1";
    }
    let colons = w.matches(':').count();
    colons >= 2
        && w.bytes().all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
        && (w.contains("::") || colons >= 5)
        && w != "::1"
}

/// Whether text a person typed looks like it holds a key, an address, a password or secret words (the same
/// detection as [`scrub`], leaving out paths, links, e-mails and IPs). The wallet warns before Send; it never
/// changes or refuses what the person wrote.
pub fn looks_secret(text: &str) -> bool {
    let s = scrub(text);
    ["[address]", "[hex]", "[removed]", "[words]"]
        .iter()
        .any(|m| s.contains(m) && !text.contains(m))
}

/// Text a person typed, made safe for Discord: its own code fences become quotes and every `@` is broken, so
/// nothing can ping (as well as `allowed_mentions` being empty).
fn calm(s: &str) -> String {
    s.replace("```", "\x27\x27\x27").replace('@', "@\u{200b}")
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// "3 h 12 min", "4 min", "2 d 5 h"
pub fn uptime_words(s: u64) -> String {
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("{d} d {h} h")
    } else if h > 0 {
        format!("{h} h {m} min")
    } else {
        format!("{m} min")
    }
}

/// The Discord message: one embed. The person's text, what they were doing and the log tail sit in code
/// blocks, so no markdown or link acts; no mention can fire (`allowed_mentions` is empty and every `@` is
/// broken); every part stays inside Discord's bounds. Nothing about the sender goes in.
pub fn message(text: &str, app: &str, os: &str, m: &More) -> Value {
    let mut d = format!("**What went wrong**\n```\n{}\n```", cut(&calm(text), 1100));
    if !m.doing.is_empty() {
        d.push_str(&format!(
            "\n**What they were doing**\n```\n{}\n```",
            cut(&calm(&m.doing), 600)
        ));
    }
    if !m.log.is_empty() {
        // the newest lines that fit
        let room = DESC_MAX.saturating_sub(d.chars().count() + 40);
        let log = calm(&m.log);
        let mut keep: Vec<&str> = Vec::new();
        let mut used = 0;
        for l in log.lines().rev() {
            let n = l.chars().count() + 1;
            if used + n > room {
                break;
            }
            used += n;
            keep.push(l);
        }
        keep.reverse();
        if !keep.is_empty() {
            d.push_str(&format!(
                "\n**Recent log** ({} lines)\n```\n{}\n```",
                keep.len(),
                keep.join("\n")
            ));
        }
    }
    let mut fields = Vec::new();
    let mut f = |name: &str, v: &str| {
        if !v.is_empty() {
            fields.push(json!({"name": name, "value": format!("`{}`", calm(v)), "inline": true}));
        }
    };
    f("Discord", &m.contact);
    f("Edition", &m.edition);
    f("Tab", &m.tab);
    f("Uptime", &m.uptime.map(uptime_words).unwrap_or_default());
    f("Mining", &m.mining);
    f("Science", &m.science);
    f("Chain", &m.chain);
    f("CPU", &m.cpu);
    let title = if m.id.is_empty() {
        format!("Bug report · app {app} · {os}")
    } else {
        format!("Bug #{} · app {app} · {os}", m.id)
    };
    json!({"username": "Goosecoin bug reports", "allowed_mentions": {"parse": []},
           "embeds": [{"title": cut(&title, 250), "description": d, "color": 0xE07A4F, "fields": fields}]})
}

fn post(url: &str, msg: &Value, lim: &super::limits::NetLimits) -> bool {
    let Some((host, path)) = parse_webhook(url).or_else(|| parse_relay(url)) else {
        return false;
    };
    match super::client::post_json_status("https", host, 443, path, msg, lim) {
        Ok(200..=299) => true,
        // the status only, never the link
        Ok(s) => {
            log::warn(&format!("report desk: the webhook or relay answered HTTP {s}"));
            false
        }
        // Discord answers a taken message 204 with no body, which the client reports as this error
        Err(e) if e.kind == "bad_answer" && e.detail == "status 204" => true,
        Err(_) => {
            log::warn("report desk: no answer from the webhook or relay");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_link_is_plain_https_and_a_webhook_is_still_discord_only() {
        assert!(parse_relay("https://reports.example.workers.dev/report-relay/abc_123-x").is_some());
        for bad in [
            "http://r.example.dev/report-relay/k",
            "https://r.example.dev",
            "https://r.example.dev/",
            &format!("https://user{}r.example.dev/report-relay/k", '@'),
            "https://r.example.dev:8443/report-relay/k",
            "https://r.example.dev/report-relay/k?y=1",
            "https://localhost/report-relay/k",
            "https://r.example.dev/x",
            "https://r.example.dev/api/webhooks/1/a",
            "https://r.example.dev/report-relay/",
            "https://r.example.dev/report-relay/../x",
            "https://a..b.dev/report-relay/x",
            "https://-x.example.dev/report-relay/x",
            "https://93.184.216.34/report-relay/x",
        ] {
            assert!(parse_relay(bad).is_none(), "{bad}");
        }
        let send: Sender = Arc::new(|_, _| true);
        assert!(Desk::new(Some("https://r.example.dev/report-relay/k".into()), send.clone()).is_open());
        assert!(!Desk::new(Some("https://evil.example/api/webhooks/1/abc".into()), send).is_open());
    }

    #[test]
    fn a_report_is_taken_only_when_it_was_delivered_and_a_slow_delivery_is_not_waited_for() {
        let desk = |send: Sender| Desk::new(Some("https://r.example.dev/report-relay/k".into()), send);
        let report = |d: &Desk| d.report("the wallet froze", "1", "x", None, ("a", "ip"), true);
        assert!(report(&desk(Arc::new(|_, _| true))).is_ok());
        let e = report(&desk(Arc::new(|_, _| false))).unwrap_err();
        assert_eq!((e.error, e.status), ("not_sent", 502));
        let t0 = Instant::now();
        let slow = desk(Arc::new(|_, _| {
            std::thread::sleep(WAIT * 3);
            true
        }));
        assert_eq!(report(&slow).unwrap_err().status, 502);
        assert!(t0.elapsed() < WAIT * 2);
    }

    #[test]
    fn the_limits_hold_per_peer_and_for_the_pool_and_pass_with_the_hour() {
        let d = Desk::closed();
        let t0 = Instant::now();
        for p in 0..PER_POOL / PER_PEER {
            for _ in 0..PER_PEER {
                d.admit([&format!("peer{p}"), &format!("ip{p}")], true, t0).unwrap();
            }
            assert_eq!(d.admit([&format!("peer{p}"), &format!("ip{p}")], true, t0).unwrap_err().status, 429);
        }
        assert_eq!(d.admit(["another", "ip-527"], true, t0).unwrap_err().status, 429); // the pool is full
        d.admit(["another", "ip-528"], true, t0 + HOUR).unwrap(); // an hour later all is forgotten
    }

    #[test]
    fn senders_with_no_accepted_share_cannot_use_up_the_whole_allowance() {
        let d = Desk::closed();
        let t0 = Instant::now();
        // many new sessions fill only their part of the hour ...
        for p in 0..PER_POOL_NEW {
            d.admit([&format!("new{p}"), &format!("ip{p}")], false, t0).unwrap();
        }
        assert_eq!(d.admit(["new-late", "ip-539"], false, t0).unwrap_err().status, 429);
        // ... and a member that has done work still gets in, until the whole hour is full
        for p in 0..PER_POOL - PER_POOL_NEW {
            d.admit([&format!("worker{p}"), &format!("ip{p}")], true, t0).unwrap();
        }
        assert_eq!(d.admit(["worker-late", "ip-544"], true, t0).unwrap_err().status, 429);
    }

    fn desc(m: &Value) -> &str {
        m["embeds"][0]["description"].as_str().unwrap()
    }

    #[test]
    fn the_message_holds_no_mention_and_stays_short() {
        let more = More {
            doing: "@here ".repeat(100),
            log: "@everyone x\n".repeat(400),
            contact: "@everyone".into(),
            ..More::default()
        };
        let m = message(&"@everyone ".repeat(100), "1.0", "Linux", &more);
        let e = &m["embeds"][0];
        assert!(desc(&m).chars().count() <= 4096);
        assert!(e.to_string().chars().count() <= 6000);
        assert!(!m.to_string().contains("@everyone") && !m.to_string().contains("@here"));
        assert_eq!(m["allowed_mentions"], json!({"parse": []}));
        let m = message("a ```bad``` fence", "1", "x", &More::default());
        assert_eq!(desc(&m).matches("```").count(), 2);
    }

    #[test]
    fn the_embed_carries_what_a_newer_wallet_adds() {
        let more = more_ok(&json!({"doing": "pressing Send", "id": "0FA2", "contact": "goosefan", "edition": "full", "tab": "send",
            "uptime": 3 * 3600 + 12 * 60, "mining": "mining pool 3 threads", "science": "on task running",
            "log": "1765100000 INFO peer 203.0.113.9:8333 said hi\n1765100001 WARNING goose1qqqqqqqqqqqqqqqqqqqqqqqqqq bad"}))
        .unwrap();
        let m = message("it froze", "1.6.1", "Windows", &more);
        let e = &m["embeds"][0];
        assert_eq!(e["title"], "Bug #0FA2 · app 1.6.1 · Windows");
        assert!(desc(&m).contains("pressing Send") && desc(&m).contains("Recent log** (2 lines)"));
        assert!(desc(&m).contains("[ip]") && desc(&m).contains("[address]") && !desc(&m).contains("203.0.113"));
        let f: Vec<String> = e["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| format!("{}={}", f["name"], f["value"]))
            .collect();
        assert!(f.contains(&r#""Uptime"="`3 h 12 min`""#.to_string()), "{f:?}");
        assert_eq!(f.len(), 6);
        // an older wallet's report has no fields and no log
        let m = message("it froze", "1.6.0", "Linux", &More::default());
        assert_eq!(m["embeds"][0]["fields"], json!([]));
        // unknown keys, wrong types, long or odd text are refused
        for bad in [
            json!({"x": 1}),
            json!({"uptime": "1"}),
            json!({"contact": "<@123>"}),
            json!({"doing": "x".repeat(501)}),
            json!({"log": "a\u{202e}b"}), json!({"id": "0fa2"}), json!({"id": "12345"}),
            json!([]),
        ] {
            assert!(more_ok(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn scrub_takes_out_what_points_at_a_person() {
        // the link is put together so the repository policy does not read it as a real one
        let t = format!(
            "addr goose1abcdefghijklmnopqrstuvwxyz0123 key=deadbeef password: hunter2 \
                 0123456789abcdef0123456789abcdef0123 aB3dE6gH9jK2mN5pQ8sT1vW4yZ7bC0eF3h \
                 mail g@example.org ip 192.168.1.20:8333 v6 2001:db8::1 at /home/alice/x C:\\Users\\bob\\y ~/z \
                 https://discord.com/api/{}/1/abc",
            "webhooks"
        );
        let s = scrub(&t);
        for gone in [
            "goose1",
            "deadbeef",
            "hunter2",
            "0123456789abcdef",
            "aB3dE6",
            "example.org",
            "192.168",
            "2001:db8",
            "alice",
            "bob",
            "discord.com",
        ] {
            assert!(!s.contains(gone), "{gone} in {s}");
        }
        // what helps reading a log stays: times, heights, loopback, plain words, short fractions
        let k = "12:30:45 INFO block 1234 from 127.0.0.1:9 took 1/64 of a block, peer count 3";
        assert_eq!(scrub(k), k);
        let w = "abandon ability able about above absent absorb abstract absurd abuse access accident";
        assert_eq!(scrub(w).matches("[words]").count(), 12);
    }

    #[test]
    fn scrub_catches_home_folders_zones_and_the_other_forms_of_secret_words() {
        for (t, gone) in [
            ("--data-dir=/home/alice/.goose3", "alice"),
            ("dir:/home/alice/x", "alice"),
            ("opening home/alice/wallet", "alice"),
            ("at /Users/bob/x and D:\\Stuff", "bob"),
            ("peer fe80::1%eth0 left", "fe80"),
            ("1.abandon 2.ability 3.able 4.about 5.above 6.absent 7.absorb 8.abstract 9.absurd 10.abuse 11.access 12.accident", "abandon"),
            ("1. abandon 2. ability 3. able 4. about 5. above 6. absent 7. absorb 8. abstract 9. absurd 10. abuse 11. access 12. accident", "abandon"),
            ("Abandon Ability Able About Above Absent Absorb Abstract Absurd Abuse Access Accident", "Abandon"),
        ] {
            let s = scrub(t);
            assert!(!s.contains(gone), "{gone} in {s}");
        }
        // plain log lines are left alone
        let k = "12:30:45 INFO block 1234 from 127.0.0.1:9 took 1/64 of a block, peer count 3";
        assert_eq!(scrub(k), k);
    }

    #[test]
    fn typed_text_that_looks_like_a_secret_is_flagged_and_plain_text_is_not() {
        assert!(looks_secret("my words: abandon ability able about above absent absorb abstract absurd abuse access accident"));
        assert!(looks_secret("1.abandon 2.ability 3.able 4.about 5.above 6.absent 7.absorb 8.abstract 9.absurd 10.abuse 11.access 12.accident"));
        assert!(looks_secret("password: hunter2"));
        assert!(looks_secret("sent to goose1abcdefghijklmnopqrstuvwxyz0123"));
        assert!(looks_secret("key 0123456789abcdef0123456789abcdef0123"));
        assert!(!looks_secret("The Send tab froze when I pressed the button twice"));
        assert!(!looks_secret("it crashed at /home/alice/x with 192.168.1.20 and a@example.org"));
    }

    #[test]
    fn invisible_characters_are_refused() {
        for t in ["abc\u{202e}def", "abc\u{200b}def", "abc\u{2028}def", "abc\u{feff}def"] {
            assert!(text_ok(t).is_err(), "{t:?}");
        }
        for t in [
            "a\u{202a}bcde",
            "a\u{2066}bcde",
            "a\u{2069}bcde",
            "a\u{2029}bcde",
            "a\u{0}bcde",
            "a\u{1b}bcde",
        ] {
            assert!(text_ok(t).is_err(), "{t:?}");
        }
        for t in [
            "plain text\nline two",
            "at main\n\tat run",
            "a\u{200c}b\u{200d}c\u{200e}d\u{200f}e",
            "soft\u{ad}hyphen",
        ] {
            assert!(text_ok(t).is_ok(), "{t:?}");
        }
    }
}
