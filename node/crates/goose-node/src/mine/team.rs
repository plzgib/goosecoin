//! Where Kessler@Home team 79 (GOOSECOIN) stands among all teams, for `GET /pool/team` (a Rust node addition,
//! read-only). The pool reads the project's public statistics file `/stats/team.gz` itself, at most once an
//! hour and only when someone asks, keeps the answer and one sample a day (`team.json` in the pool's folder),
//! and serves that: wallets and web pages ask the pool and never contact the statistics site.
//!
//! Everything read from the file is taken as numbers, except the public names of the teams on the leaderboard
//! the answer lists (`ladder`: the top ten and team 79's neighbours), each cleaned as worker names are
//! ([`super::science::clean_name`]: no control or invisible characters, 40 characters at most). Every size is
//! bounded. Nothing here touches the chain, the pool's shares or its file `pool.sqlite3`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};

pub const TEAM: u64 = 79;
pub const FILE: &str = "team.json";
/// A good read is kept this long; after a failed one the file is asked for again after `RETRY`.
pub const KEEP: u64 = 3600;
pub const RETRY: u64 = 600;
/// The most of the packed file read, and the most it may unpack to.
pub const MAX_PACKED: usize = 2 << 20;
pub const MAX_XML: usize = 16 << 20;
/// Daily samples kept, and how many of the newest the answer lists.
const DAYS_KEPT: usize = 800;
const DAYS_SHOWN: usize = 30;
/// What a kept sample must have, as whole numbers.
const DAY_FIELDS: [&str; 7] = ["day", "time", "rank", "rank_recent", "teams", "credit", "recent_credit"];
/// The leaderboard served beside the team's numbers: the top `LADDER_TOP` places, `LADDER_NEAR` places on either
/// side of the team, and while the team is near the top (its neighbours within `LADDER_ALL`) every team above it,
/// so a page can tell how long passing all of them takes.
const LADDER_TOP: usize = 10;
const LADDER_NEAR: usize = 2;
const LADDER_ALL: usize = 30;

// ---------------------------------------------------------------------------------- gzip (RFC 1952, 1951)

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    bit: u32,
    n: u32,
}

impl Bits<'_> {
    /// The next `k` bits (0 to 16), lowest first.
    fn take(&mut self, k: u32) -> Option<u32> {
        while self.n < k {
            self.bit |= (*self.d.get(self.pos)? as u32) << self.n;
            self.pos += 1;
            self.n += 8;
        }
        let v = self.bit & ((1 << k) - 1);
        self.bit >>= k;
        self.n -= k;
        Some(v)
    }
}

/// A canonical Huffman code: how many codes of each length, and the symbols in code order.
struct Huff {
    count: [u16; 16],
    symbol: Vec<u16>,
}

fn huff(lengths: &[u8]) -> Option<Huff> {
    let mut count = [0u16; 16];
    for &l in lengths {
        count[l as usize & 15] += 1;
    }
    let mut left = 1i32;
    for c in &count[1..] {
        left = (left << 1) - *c as i32;
        if left < 0 {
            return None; // more codes than the lengths allow
        }
    }
    let mut at = [0u16; 16];
    for l in 1..15 {
        at[l + 1] = at[l] + count[l];
    }
    let mut symbol = vec![0u16; lengths.len()];
    for (s, &l) in lengths.iter().enumerate() {
        if l != 0 {
            symbol[at[l as usize & 15] as usize] = s as u16;
            at[l as usize & 15] += 1;
        }
    }
    Some(Huff { count, symbol })
}

fn symbol(b: &mut Bits, h: &Huff) -> Option<usize> {
    let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
    for len in 1..16 {
        code |= b.take(1)? as i32;
        let count = h.count[len] as i32;
        if code - count < first {
            return h.symbol.get((index + code - first) as usize).map(|s| *s as usize);
        }
        index += count;
        first = (first + count) << 1;
        code <<= 1;
    }
    None
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
];
const LEN_MORE: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DIST_MORE: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
];
const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// The two codes a block of type 2 carries in front of its data.
fn sent_codes(b: &mut Bits) -> Option<(Huff, Huff)> {
    let (nlen, ndist, ncode) = (
        b.take(5)? as usize + 257,
        b.take(5)? as usize + 1,
        b.take(4)? as usize + 4,
    );
    if nlen > 286 || ndist > 30 {
        return None;
    }
    let mut cl = [0u8; 19];
    for &o in &ORDER[..ncode] {
        cl[o] = b.take(3)? as u8;
    }
    let h = huff(&cl)?;
    let mut lens = vec![0u8; nlen + ndist];
    let mut i = 0;
    while i < lens.len() {
        let (v, rep) = match symbol(b, &h)? {
            s @ 0..=15 => (s as u8, 1),
            16 => (*lens.get(i.checked_sub(1)?)?, 3 + b.take(2)? as usize),
            17 => (0, 3 + b.take(3)? as usize),
            _ => (0, 11 + b.take(7)? as usize),
        };
        lens.get_mut(i..i + rep)?.fill(v);
        i += rep;
    }
    if lens[256] == 0 {
        return None; // no way to end the block
    }
    Some((huff(&lens[..nlen])?, huff(&lens[nlen..])?))
}

/// Unpacks a deflate stream to at most `max` bytes. Returns the bytes and how much of `d` the stream took.
fn inflate(d: &[u8], max: usize) -> Option<(Vec<u8>, usize)> {
    let mut b = Bits {
        d,
        pos: 0,
        bit: 0,
        n: 0,
    };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = b.take(1)?;
        let kind = b.take(2)?;
        if kind == 0 {
            // as it is: the bits left of this byte are dropped (fewer than 8 are ever held), then length and its complement
            (b.bit, b.n) = (0, 0);
            let h = d.get(b.pos..b.pos + 4)?;
            let len = u16::from_le_bytes([h[0], h[1]]);
            if len != !u16::from_le_bytes([h[2], h[3]]) || out.len() + len as usize > max {
                return None;
            }
            out.extend_from_slice(d.get(b.pos + 4..b.pos + 4 + len as usize)?);
            b.pos += 4 + len as usize;
        } else {
            let (lit, dist) = match kind {
                1 => {
                    let mut l = [8u8; 288];
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    (huff(&l)?, huff(&[5u8; 30])?)
                }
                2 => sent_codes(&mut b)?,
                _ => return None,
            };
            loop {
                let s = symbol(&mut b, &lit)?;
                if s < 256 {
                    if out.len() >= max {
                        return None;
                    }
                    out.push(s as u8);
                } else if s == 256 {
                    break;
                } else {
                    let s = s - 257;
                    let len = *LEN_BASE.get(s)? as usize + b.take(LEN_MORE[s] as u32)? as usize;
                    let ds = symbol(&mut b, &dist)?;
                    let back = *DIST_BASE.get(ds)? as usize + b.take(DIST_MORE[ds] as u32)? as usize;
                    if back > out.len() || out.len() + len > max {
                        return None;
                    }
                    for _ in 0..len {
                        out.push(out[out.len() - back]);
                    }
                }
            }
        }
        if last == 1 {
            return Some((out, b.pos));
        }
    }
}

pub fn crc32(d: &[u8]) -> u32 {
    let mut c = !0u32;
    for &x in d {
        c ^= x as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(c & 1));
        }
    }
    !c
}

/// Unpacks a gzip file (its first member) to at most `max` bytes; None for anything that is not one, is cut
/// short, is larger, or whose length or checksum does not match.
pub fn gunzip(d: &[u8], max: usize) -> Option<Vec<u8>> {
    if d.len() < 18 || d[..3] != [0x1f, 0x8b, 8] {
        return None;
    }
    let (flags, mut p) = (d[3], 10usize);
    if flags & 4 != 0 {
        p += 2 + u16::from_le_bytes([*d.get(p)?, *d.get(p + 1)?]) as usize; // an extra field
    }
    for text in [8, 16] {
        if flags & text != 0 {
            p += d.get(p..)?.iter().position(|c| *c == 0)? + 1; // the file's name, a comment
        }
    }
    if flags & 2 != 0 {
        p += 2;
    }
    let (out, used) = inflate(d.get(p..)?, max)?;
    let end = d.get(p + used..p + used + 8)?;
    let word = |i: usize| u32::from_le_bytes([end[i], end[i + 1], end[i + 2], end[i + 3]]);
    (word(4) == out.len() as u32 && word(0) == crc32(&out)).then_some(out)
}

// ---------------------------------------------------------------------------------- the team file

/// Where one team stands. Credit is whole credit (the file's fractions are dropped).
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub rank: u64,        // by total credit: 1 is the most
    pub rank_recent: u64, // by recent average credit
    pub teams: u64,
    pub credit: u64,
    pub recent_credit: u64,
    pub created: Option<u64>,   // when the team was made, as the file says
    pub gap_ahead: Option<u64>, // credit the team one place up has more; None in first place
    pub ladder: Vec<Rung>,      // the top ten and the team's neighbours, best first
}

/// One team on the leaderboard: its place, its cleaned public name (None when nothing is left of it), whole
/// credit, recent average credit a day, and whether it is the watched team.
#[derive(Clone, Debug, PartialEq)]
pub struct Rung {
    pub rank: u64,
    pub name: Option<String>,
    pub credit: u64,
    pub recent_credit: u64,
    pub us: bool,
}

impl Rung {
    fn json(&self) -> Value {
        json!({"rank": self.rank, "name": self.name, "credit": self.credit, "recent_credit": self.recent_credit, "us": self.us})
    }
}

fn field<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let i = s.find(&format!("<{name}>"))? + name.len() + 2;
    Some(s[i..i + s[i..].find(&format!("</{name}>"))?].trim())
}

/// Reads BOINC's team export (`<team>` entries with `id`, `name`, `total_credit`, `expavg_credit`, `create_time`).
/// An entry without an id or a credit that reads as a number is skipped. None when `team` is not in it.
/// Teams with the same credit share a place.
pub fn standing(xml: &[u8], team: u64) -> Option<Standing> {
    let text = String::from_utf8_lossy(xml);
    let credit = |part: &str, name: &str| {
        field(part, name)?
            .parse::<f64>()
            .ok()
            .filter(|c| c.is_finite() && *c >= 0.0)
    };
    let (mut all, mut ours) = (Vec::new(), None);
    let mut rows: Vec<(f64, f64, u64, &str)> = Vec::new(); // total, recent, id, the part of the file (named later)
    for part in text.split("<team>").skip(1) {
        let part = part.split("</team>").next().unwrap_or("");
        let (Some(id), Some(total)) = (
            field(part, "id").and_then(|i| i.parse::<u64>().ok()),
            credit(part, "total_credit"),
        ) else {
            continue;
        };
        let recent = credit(part, "expavg_credit").unwrap_or(0.0);
        if id == team {
            ours = Some((
                total,
                recent,
                field(part, "create_time").and_then(|n| n.parse::<u64>().ok()),
            ));
        }
        all.push((total, recent));
        rows.push((total, recent, id, part));
    }
    let (total, recent, created) = ours?;
    let ahead = all.iter().map(|t| t.0).filter(|t| *t > total);
    // the leaderboard: best first (ties by id, so the order is the same on every read); only the listed are named
    rows.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)));
    let at = rows.iter().position(|r| r.2 == team).unwrap_or(0);
    let near = at.saturating_sub(LADDER_NEAR)..=at + LADDER_NEAR;
    let ladder = rows
        .iter()
        .enumerate()
        .filter(|(i, _)| *i < LADDER_TOP || near.contains(i) || (at + LADDER_NEAR < LADDER_ALL && *i < at))
        .map(|(_, r)| Rung {
            rank: 1 + all.iter().filter(|t| t.0 > r.0).count() as u64,
            // the project keeps team names escaped and the file escapes them again ("&amp;amp;"): read back once
            // here and once more in clean_name, then cleaned and cut short
            name: field(r.3, "name").and_then(|n| super::science::clean_name(&super::science::unescape(n))),
            credit: r.0 as u64,
            recent_credit: r.1 as u64,
            us: r.2 == team,
        })
        .collect();
    Some(Standing {
        rank: 1 + ahead.clone().count() as u64,
        rank_recent: 1 + all.iter().filter(|t| t.1 > recent).count() as u64,
        teams: all.len() as u64,
        credit: total as u64,
        recent_credit: recent as u64,
        created,
        gap_ahead: ahead.min_by(f64::total_cmp).map(|t| (t - total).ceil() as u64),
        ladder,
    })
}

// ---------------------------------------------------------------------------------- what the pool keeps

/// Where the file is read from: (scheme, host, port).
pub type Source = (String, String, u16);

#[derive(Default)]
struct Inner {
    source: Option<Source>,
    file: Option<PathBuf>,
    days: Vec<Value>,   // one sample a UTC day, oldest first: {day, time, rank, ...}
    ladder: Vec<Value>, // the newest read's leaderboard (kept in the file beside the samples)
    tried: Option<u64>,
    good: bool, // the last read worked
    busy: bool,
}

/// The pool's knowledge of the team. Off (always "not ready", nothing fetched) until `watch` is called.
#[derive(Default)]
pub struct TeamStats {
    inner: Mutex<Inner>,
}

impl TeamStats {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Turns the reading on: the statistics site, and the pool's folder where the daily samples are kept.
    /// Of a samples file only what reads as a sample is taken (a damaged file starts the samples afresh).
    pub fn watch(&self, source: Source, dir: &Path) {
        let file = dir.join(FILE);
        let mut days: Vec<Value> = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.get("days").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        days.retain(|d| d.is_object() && DAY_FIELDS.iter().all(|k| d[*k].is_u64()));
        days.sort_by_key(|d| d["day"].as_u64());
        let ladder = read_ladder(&file);
        let mut g = self.lock();
        (g.source, g.file, g.days, g.ladder) = (Some(source), Some(file), days, ladder);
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

    /// The end of a read: a standing becomes today's sample (the day's last read stays) and is written down.
    /// A clock that reads a day before the newest sample changes nothing: no sample is ever lost to it.
    pub fn done(&self, now: u64, got: Option<Standing>) {
        let mut g = self.lock();
        (g.busy, g.good) = (false, got.is_some());
        let (Some(s), day) = (got, now / 86_400) else { return };
        let newest = g.days.last().and_then(|d| d["day"].as_u64());
        if newest.is_some_and(|d| d > day) {
            return;
        }
        if newest == Some(day) {
            g.days.pop();
        }
        g.days.push(
            json!({"day": day, "time": now, "rank": s.rank, "rank_recent": s.rank_recent, "teams": s.teams,
            "credit": s.credit, "recent_credit": s.recent_credit, "gap_ahead": s.gap_ahead, "created": s.created}),
        );
        g.ladder = s.ladder.iter().map(Rung::json).collect();
        let extra = g.days.len().saturating_sub(DAYS_KEPT);
        g.days.drain(1..1 + extra); // the first sample stays: it is where the counting began
        let (file, text) = (
            g.file.clone(),
            json!({"team": TEAM, "days": g.days, "ladder": g.ladder}).to_string(),
        );
        drop(g); // the file is written outside the lock: an answer never waits for the disk
        let Some(file) = file else { return };
        let tmp = file.with_extension("tmp");
        let written = std::fs::File::create(&tmp)
            .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()).and_then(|_| f.sync_all()))
            .and_then(|_| std::fs::rename(&tmp, &file));
        if written.is_err() {
            crate::net::guard::log::warn("the pool could not write its team samples");
        }
    }

    /// The answer of `GET /pool/team`.
    pub fn answer(&self, now: u64) -> Value {
        let g = self.lock();
        let Some(d) = g.days.last() else {
            return json!({"ok": true, "team": TEAM, "ready": false, "time": now});
        };
        let brief = |d: &Value| json!({"day": d["day"], "rank": d["rank"], "teams": d["teams"], "credit": d["credit"]});
        let shown = &g.days[g.days.len().saturating_sub(DAYS_SHOWN)..];
        json!({"ok": true, "team": TEAM, "ready": true, "time": now, "updated": d["time"], "rank": d["rank"],
            "rank_recent": d["rank_recent"], "teams": d["teams"], "credit": d["credit"],
            "recent_credit": d["recent_credit"], "gap_ahead": d["gap_ahead"], "created": d["created"],
            "first": brief(&g.days[0]), "history": shown.iter().map(brief).collect::<Vec<_>>(), "ladder": g.ladder})
    }
}

/// The leaderboard kept in a samples file: only rows of the right shape, a name only as cleaned text, at most
/// as many as one read makes. Empty for an older file or a damaged one.
fn read_ladder(file: &Path) -> Vec<Value> {
    let v = std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or_default();
    let rows = v.get("ladder").and_then(Value::as_array).cloned().unwrap_or_default();
    rows.iter()
        .filter_map(|r| {
            let n = |k: &str| r[k].as_u64();
            // a kept name was cleaned when it was read: it is checked, never read back again (that would change it)
            let name = match &r["name"] {
                Value::Null => None,
                Value::String(s) if !s.is_empty() && s.chars().count() <= 40 && !s.chars().any(char::is_control) => {
                    Some(s.clone())
                }
                _ => return None,
            };
            Some(
                Rung {
                    rank: n("rank").filter(|k| *k > 0)?,
                    name,
                    credit: n("credit")?,
                    recent_credit: n("recent_credit")?,
                    us: r["us"].as_bool()?,
                }
                .json(),
            )
        })
        .take(LADDER_ALL)
        .collect()
}

/// One read of the statistics file: fetch, unpack, find the team. None for any failure (logged in words).
pub fn read(source: &Source, lim: &crate::net::limits::NetLimits) -> Option<Standing> {
    let (scheme, host, port) = source;
    let got = crate::net::client::fetch_bytes(scheme, host, *port, "/stats/team.gz", MAX_PACKED, lim);
    let s = match got {
        Ok((200, body, _)) => gunzip(&body, MAX_XML).and_then(|xml| standing(&xml, TEAM)),
        _ => None,
    };
    if s.is_none() {
        crate::net::guard::log::warn("the team statistics could not be read; the pool keeps what it has");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    const XML: &str = include_str!("../../tests/data/team.xml");

    #[test]
    fn gzip_files_of_every_block_kind_unpack_and_damaged_ones_do_not() {
        for (name, hex) in [
            ("sent codes", include_str!("../../tests/data/team.dynamic.hex")),
            ("fixed codes", include_str!("../../tests/data/team.fixed.hex")),
            ("as it is", include_str!("../../tests/data/team.stored.hex")),
        ] {
            let gz = unhex(hex.trim());
            assert_eq!(gunzip(&gz, MAX_XML).as_deref(), Some(XML.as_bytes()), "{name}");
            assert_eq!(gunzip(&gz, XML.len() - 1), None, "{name}: larger than allowed");
            assert_eq!(gunzip(&gz[..gz.len() - 9], MAX_XML), None, "{name}: cut short");
            let mut bad = gz.clone();
            let at = bad.len() - 6;
            bad[at] ^= 1;
            assert_eq!(gunzip(&bad, MAX_XML), None, "{name}: wrong checksum");
            // no input panics or runs away, whatever byte is damaged
            for i in 0..gz.len() {
                let mut bad = gz.clone();
                bad[i] ^= 0x55;
                let _ = gunzip(&bad, 1 << 16);
            }
        }
        assert_eq!(gunzip(b"<html>not a gzip file at all</html>", MAX_XML), None);
    }

    /// Gzip member of stored blocks, so a test can hit the 16 MiB unpacked bound without a compressor.
    fn gzip_store(raw: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        if raw.is_empty() {
            out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
        } else {
            let mut i = 0;
            while i < raw.len() {
                let n = (raw.len() - i).min(65535);
                let last = i + n == raw.len();
                out.push(if last { 1 } else { 0 });
                out.extend_from_slice(&(n as u16).to_le_bytes());
                out.extend_from_slice(&(!(n as u16)).to_le_bytes());
                out.extend_from_slice(&raw[i..i + n]);
                i += n;
            }
        }
        out.extend_from_slice(&crc32(raw).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out
    }

    fn padded_team_xml(n: usize) -> Vec<u8> {
        let mut xml = XML.as_bytes().to_vec();
        assert!(n >= xml.len());
        xml.resize(n, b' ');
        xml
    }

    #[test]
    fn unpack_keeps_the_sixteen_mib_bound_and_refuses_more_or_corrupt() {
        let below = gzip_store(&padded_team_xml(MAX_XML - 1));
        let at = gzip_store(&padded_team_xml(MAX_XML));
        let above = gzip_store(&padded_team_xml(MAX_XML + 1));
        assert_eq!(gunzip(&below, MAX_XML).map(|v| v.len()), Some(MAX_XML - 1));
        assert_eq!(gunzip(&at, MAX_XML).map(|v| v.len()), Some(MAX_XML));
        assert_eq!(gunzip(&above, MAX_XML), None, "unpacked over 16 MiB");
        assert_eq!(gunzip(b"\x1f\x8b\x08not-a-valid-gzip-member", MAX_XML), None);
        assert!(standing(&gunzip(&below, MAX_XML).unwrap(), TEAM).is_some());
        assert!(standing(&gunzip(&at, MAX_XML).unwrap(), TEAM).is_some());
    }

    #[test]
    fn a_failed_team_read_keeps_the_last_good_standing() {
        let stats = TeamStats::default();
        let dir = std::env::temp_dir().join(format!("goose-team-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        stats.watch(("http".into(), "127.0.0.1".into(), 9), &dir);
        let good = standing(XML.as_bytes(), TEAM).unwrap();
        stats.done(1_700_000_000, Some(good.clone()));
        let kept = stats.answer(1_700_000_000);
        stats.done(1_700_000_100, None);
        let after = stats.answer(1_700_000_100);
        assert_eq!(after["ready"], json!(true));
        assert_eq!(after["credit"], kept["credit"]);
        assert_eq!(after["rank"], kept["rank"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_team_stands_where_its_credit_puts_it() {
        let s = standing(XML.as_bytes(), TEAM).unwrap();
        let want = Standing {
            rank: 2,
            rank_recent: 1,
            teams: 4,
            credit: 11_504_327,
            recent_credit: 910_075,
            created: Some(1_795_981_784),
            gap_ahead: Some(1_231_711),
            ladder: s.ladder.clone(),
        };
        assert_eq!(s, want);
        // the leaderboard: every team here (four, under the top ten), best first, names read back and cleaned
        let names: Vec<_> = s.ladder.iter().map(|r| (r.rank, r.name.as_deref(), r.us)).collect();
        assert_eq!(
            names,
            [
                (1, Some("Alpha & Co"), false),
                (2, Some("GOOSECOIN"), true),
                (3, Some("Beta"), false),
                (4, Some("Gamma <team>"), false)
            ]
        );
        assert_eq!((s.ladder[1].credit, s.ladder[1].recent_credit), (11_504_327, 910_075));
        // first place has nobody ahead; a team that is not in the file has no standing; an entry that does not read is skipped
        assert_eq!(
            standing(XML.as_bytes(), 3).map(|s| (s.rank, s.gap_ahead)),
            Some((1, None))
        );
        assert_eq!(standing(XML.as_bytes(), 80), None);
        let nan = b"<teams><team><id>79</id><total_credit>nan</total_credit></team></teams>";
        assert_eq!(standing(nan, TEAM), None);
    }

    fn sample(rank: u64) -> Standing {
        Standing {
            rank,
            rank_recent: 1,
            teams: 80,
            credit: 100 * (90 - rank),
            recent_credit: 5,
            created: None,
            gap_ahead: Some(7),
            ladder: vec![Rung {
                rank,
                name: Some("GOOSECOIN".into()),
                credit: 1,
                recent_credit: 5,
                us: true,
            }],
        }
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("goose-team-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn one_sample_a_day_is_kept_and_read_back() {
        let dir = folder("days");
        let src: Source = ("http".into(), "127.0.0.1".into(), 9);
        let t = TeamStats::default();
        assert_eq!(t.due(1000), None, "off until watched");
        assert_eq!(t.answer(1000)["ready"], json!(false));
        t.watch(src.clone(), &dir);
        let day = 86_400;
        assert!(t.due(day).is_some() && t.due(day + 1).is_none(), "one read at a time");
        t.done(day + 2, None);
        let retry = t.due(day + RETRY - 1).is_none() && t.due(day + RETRY).is_some();
        assert!(retry, "a failed read is tried again later");
        t.done(day + RETRY + 5, Some(sample(31)));
        assert!(t.due(day + RETRY + KEEP - 1).is_none() && t.due(day + RETRY + KEEP).is_some());
        t.done(day + RETRY + KEEP, Some(sample(30))); // the same day: its sample is replaced
        assert!(t.due(3 * day).is_some());
        t.done(3 * day, Some(sample(9)));
        t.done(2 * day, Some(sample(50))); // a clock that went back a day changes nothing
        let again = TeamStats::default();
        again.watch(src, &dir);
        for t in [&t, &again] {
            let v = t.answer(3 * day + 60);
            let head = (
                v["ready"].clone(),
                v["rank"].clone(),
                v["teams"].clone(),
                v["updated"].clone(),
            );
            assert_eq!(head, (json!(true), json!(9), json!(80), json!(3 * day)));
            assert_eq!(v["first"], json!({"day": 1, "rank": 30, "teams": 80, "credit": 6000}));
            assert_eq!(v["history"].as_array().unwrap().len(), 2, "{v}");
            let rest = (v["time"].clone(), v["created"].clone(), v["gap_ahead"].clone());
            assert_eq!(rest, (json!(3 * day + 60), Value::Null, json!(7)));
            assert_eq!(
                v["ladder"],
                json!([{"rank": 9, "name": "GOOSECOIN", "credit": 1, "recent_credit": 5, "us": true}])
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_samples_file_is_read_for_what_it_holds_and_many_days_are_trimmed() {
        let dir = folder("damaged");
        let src: Source = ("http".into(), "127.0.0.1".into(), 9);
        let good = |day: u64| json!({"day": day, "time": day * 86_400, "rank": 40, "rank_recent": 3, "teams": 80, "credit": 1, "recent_credit": 1});
        for text in ["not json", "{\"days\":[1,[],{\"day\":5},null]}", "{\"days\":7}"] {
            std::fs::write(dir.join(FILE), text).unwrap();
            let t = TeamStats::default();
            t.watch(src.clone(), &dir);
            assert_eq!(t.answer(9)["ready"], json!(false), "{text}");
        }
        // samples among rubbish are kept, in day order, and the answer lists the newest 30 with the first one apart
        let mut days: Vec<Value> = (2..=40).rev().map(good).collect();
        days.insert(3, json!("rubbish"));
        std::fs::write(dir.join(FILE), json!({"days": days}).to_string()).unwrap();
        let t = TeamStats::default();
        t.watch(src, &dir);
        let v = t.answer(9);
        let h = v["history"].as_array().unwrap();
        assert_eq!(
            (
                h.len(),
                h[0]["day"].clone(),
                h[29]["day"].clone(),
                v["first"]["day"].clone()
            ),
            (30, json!(11), json!(40), json!(2))
        );
        // past the most samples kept, the oldest go and the first one stays
        for day in 41..41 + DAYS_KEPT as u64 {
            t.done(day * 86_400, Some(sample(9)));
        }
        let g = t.lock();
        assert_eq!(
            (g.days.len(), g.days[0]["day"].clone(), g.days[1]["day"].clone()),
            (DAYS_KEPT, json!(2), json!(42))
        );
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_kept_ladder_reads_back_unchanged_and_only_in_shape() {
        let dir = folder("ladder");
        let src: Source = ("http".into(), "127.0.0.1".into(), 9);
        let day = json!({"day": 3, "time": 3 * 86_400, "rank": 2, "rank_recent": 1, "teams": 9, "credit": 5, "recent_credit": 1});
        let long = "x".repeat(41);
        let ladder = json!([
            {"rank": 1, "name": "AT&amp;T", "credit": 9, "recent_credit": 1, "us": false},
            {"rank": 2, "name": null, "credit": 5, "recent_credit": 1, "us": true},
            {"rank": 3, "name": long, "credit": 4, "recent_credit": 1, "us": false},
            {"rank": 0, "name": "no place", "credit": 4, "recent_credit": 1, "us": false},
            {"rank": 4, "name": "bad\u{7}bell", "credit": 4, "recent_credit": 1, "us": false},
            {"rank": 5, "name": "Fine", "credit": "lots", "recent_credit": 1, "us": false}
        ]);
        std::fs::write(dir.join(FILE), json!({"days": [day], "ladder": ladder}).to_string()).unwrap();
        let t = TeamStats::default();
        t.watch(src, &dir);
        let v = t.answer(9);
        let names: Vec<_> = v["ladder"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r["rank"].clone(), r["name"].clone()))
            .collect();
        // a name once cleaned is not read back again ("AT&amp;T" stays as the team wrote it)
        assert_eq!(names, [(json!(1), json!("AT&amp;T")), (json!(2), Value::Null)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_ladder_lists_everyone_above_near_the_top_and_the_top_ten_and_neighbours_further_down() {
        // 40 teams, team i has credit 1000 - i, so team i is in place i + 1
        let xml: String = (0..40u64)
            .map(|i| {
                format!(
                    "<team><id>{}</id><name>T{i}</name><total_credit>{}</total_credit></team>",
                    100 + i,
                    1000 - i
                )
            })
            .collect();
        let places = |id: u64| {
            standing(xml.as_bytes(), id)
                .unwrap()
                .ladder
                .iter()
                .map(|r| r.rank)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            places(117),
            (1..=20).collect::<Vec<_>>(),
            "place 18: everyone above and 2 below"
        );
        let far: Vec<u64> = (1..=10).chain(34..=38).collect();
        assert_eq!(places(135), far, "place 36: the top ten and 2 on either side");
        assert_eq!(places(100), (1..=10).collect::<Vec<_>>(), "first place: the top ten");
        assert_eq!(places(139), (1..=10).chain(38..=40).collect::<Vec<_>>(), "last place");
    }
}
