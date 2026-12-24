//! `/api/explorer/` (INTERFACE §3), answered from the index of explorer.rs. Its thread follows the best chain;
//! each answer is read from what that thread last wrote, on a read-only connection of its own.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use goose_rules::block::{check_body, dev_part};
use goose_rules::codec::Tx;
use goose_rules::hash::{is_reserved, Addr, BURN, POOL, VAULT};
use goose_rules::offer::decode_tx;
use goose_rules::params::Params;
use goose_rules::state::State;
use rusqlite::types::Value as Sql;
use rusqlite::Connection;
use serde_json::{Map, Value};

use crate::chainstats::DAY;
use crate::explorer::*;
use crate::store::DB_NAME;
use crate::waiting::Entry;
use crate::{addr, hex, Fault};

use super::guard::log;
use super::jobs::Class;
use super::node::{Explore, Node};
use super::wire::{self, bad, Refused, W};

type R<T> = Result<T, Fault>;

/// While it catches up, the index shows what it has after this many blocks.
const BATCH: u64 = 5_000;
/// How often it looks for a new block.
const LOOK: Duration = Duration::from_millis(250);
/// Lines of a history, blocks and sends on one page.
const PAGE: usize = 25;
/// Days in one answer.
const DAYS: usize = 400;

/// What `before` and `height` are when they are left out: more than any of them.
const NO_CURSOR: u64 = 1 << 62;

/// Every call, the names its query must have and those it may have.
pub const CALLS: [(&str, &[&str], &[&str]); 9] = [
    ("/api/explorer/overview", &[], &[]),
    ("/api/explorer/address", &["addr"], &[]),
    ("/api/explorer/history", &["addr"], &["kind", "before"]),
    ("/api/explorer/days", &[], &["addr"]),
    ("/api/explorer/blocks", &[], &["before"]),
    ("/api/explorer/block", &["height"], &[]),
    ("/api/explorer/sends", &[], &["before"]),
    ("/api/explorer/top", &[], &[]),
    ("/api/explorer/waiting", &[], &["addr"]),
];
const KINDS: [&str; 5] = ["all", "in", "out", "mined", "science"];

pub struct Explorer {
    p: Arc<Params>,
    dir: PathBuf,
    /// what the answers read; None until the index has written something
    shown: Mutex<Option<Shown>>,
    stopped: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// The index as of `at`: its file and the state after the same block, so that they never disagree.
struct Shown {
    p: Arc<Params>,
    db: Connection,
    node: Connection,
    at: At,
    state: Arc<State>,
    /// the answers without a query, which are the same for everyone until the next block
    kept: Map<String, Value>,
}

impl Explorer {
    pub fn new(p: Arc<Params>, dir: &Path) -> Explorer {
        Explorer {
            p,
            dir: dir.into(),
            shown: Mutex::new(None),
            stopped: AtomicBool::new(false),
            thread: Mutex::new(None),
        }
    }

    /// The answers stop for good; the node goes on.
    fn stop(&self, why: &str) {
        if !self.stopped.swap(true, Ordering::SeqCst) {
            log::error(&format!(
                "the explorer stopped answering until the node starts again ({FILE} can be deleted then): {}",
                log::esc(why, 300)
            ));
        }
    }

    fn follow(&self, node: &Node) -> R<()> {
        if self.p.first_state().account_count() > 0 {
            return Err(Fault("it follows a chain that starts with no balances".into()));
        }
        let mut ix = loop {
            match Index::open(self.p.clone(), &self.dir) {
                Ok(ix) => break ix,
                Err(e) => log::error(&format!(
                    "the explorer cannot start and tries again: {}",
                    log::esc(&e.0, 300)
                )),
            }
            for _ in 0..40 {
                if node.stopping() {
                    return Ok(());
                }
                std::thread::sleep(LOOK);
            }
        };
        let mut steps = || {
            while !node.stopping() && !self.stopped.load(Ordering::SeqCst) {
                let more = ix.step()?;
                if ix.open.is_some_and(|n| !more || n >= BATCH) {
                    self.show(&mut ix)?;
                }
                if !more {
                    std::thread::sleep(LOOK);
                }
            }
            Ok(())
        };
        let end = steps();
        // the last connection to leave a file tidies up its WAL, and one that only reads cannot
        *self.shown.lock().unwrap() = None;
        end
    }

    /// What the index has written since the last time, all at once: the answers wait for it.
    fn show(&self, ix: &mut Index) -> R<()> {
        let mut g = self.shown.lock().unwrap();
        ix.commit()?;
        let (db, node) = match g.take() {
            Some(s) => (s.db, s.node),
            None => (read_only(&self.dir.join(FILE))?, read_only(&self.dir.join(DB_NAME))?),
        };
        *g = Some(Shown {
            p: self.p.clone(),
            db,
            node,
            at: ix.at,
            state: ix.state.clone(),
            kept: Map::new(),
        });
        Ok(())
    }
}

impl Explore for Explorer {
    fn start(self: Arc<Self>, node: &Arc<Node>) {
        let (me, node) = (self.clone(), node.clone());
        let run = move || match catch_unwind(AssertUnwindSafe(|| me.follow(&node))) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => me.stop(&e.0),
            Err(_) => me.stop("the index panicked"),
        };
        *self.thread.lock().unwrap() = Some(
            std::thread::Builder::new()
                .name("explorer".into())
                .spawn(run)
                .expect("a thread"),
        );
    }

    fn join(&self) {
        if let Some(h) = self.thread.lock().unwrap().take() {
            let _ = h.join();
        }
    }

    fn answer(&self, n: &Node, path: &str, q: &BTreeMap<String, String>) -> W<Value> {
        let (path, must, may) = CALLS.iter().find(|c| c.0 == path).expect("a call of the table");
        let known = |k: &String| must.contains(&k.as_str()) || may.contains(&k.as_str());
        if !must.iter().all(|k| q.contains_key(*k)) || !q.keys().all(known) {
            return Err(bad(format!("query: this call needs {must:?} and may have {may:?}")));
        }
        let goose1 = |a: &String| a.starts_with("goose1").then(|| addr::decode(a)).flatten();
        let a = q
            .get("addr")
            .map(|a| goose1(a).ok_or_else(|| bad("addr: a goose1 address expected")))
            .transpose()?;
        let number = |k: &str| {
            q.get(k)
                .map_or(Ok(NO_CURSOR), |v| wire::decimal_str(v, k, 19, Some(NO_CURSOR - 1)))
        };
        let (before, height) = (number("before")?, number("height")?);
        let kind = q.get("kind").map_or("all", String::as_str);
        if !KINDS.contains(&kind) {
            return Err(bad(format!("kind: one of {KINDS:?}")));
        }
        let stopped = || {
            Refused::new(
                "explorer_stopped",
                "the explorer's own check failed or it cannot read its file, so it shows nothing",
                503,
            )
        };
        if self.stopped.load(Ordering::SeqCst) {
            return Err(stopped());
        }
        if path.ends_with("/waiting") {
            return waiting(n, a);
        }
        let mut g = self.shown.lock().unwrap();
        let s = g
            .as_mut()
            .ok_or_else(|| Refused::new("not_ready", "the explorer is reading the chain, try again soon", 503))?;
        let mut v = match s.kept.get(*path).filter(|_| q.is_empty()) {
            Some(v) => v.clone(),
            None => {
                let made = match (path.rsplit('/').next().unwrap(), a) {
                    ("overview", _) => s.overview(),
                    ("address", Some(a)) => s.address(&a),
                    ("history", Some(a)) => s.history(&a, kind, before),
                    ("days", Some(a)) => s.address_days(&a),
                    ("days", None) => s.chain_days(),
                    ("blocks", _) => s.blocks(before),
                    ("block", _) => s.block(height),
                    ("sends", _) => s.sends(before),
                    _ => s.top(),
                };
                let v = made.map_err(|e| {
                    self.stop(&e.0);
                    stopped()
                })?;
                if q.is_empty() {
                    s.kept.insert((*path).into(), v.clone());
                }
                v
            }
        };
        if v.is_null() && height == NO_CURSOR {
            return Err(bad("before: too old, read the list again from its first page"));
        }
        if v.is_null() {
            return Err(Refused::new("not_found", "no such block here", 404));
        }
        v["ok"] = true.into();
        if path.ends_with("/overview") {
            v["tip"] = text(n.tip().height);
        }
        if height == NO_CURSOR {
            v["height"] = text(s.at.height);
        }
        Ok(v)
    }
}

fn obj(kv: Vec<(&str, Value)>) -> Value {
    Value::Object(kv.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn text(x: impl Into<i128>) -> Value {
    Value::String(x.into().to_string())
}

fn goose1(a: &Addr) -> Value {
    Value::String(addr::encode(a))
}

fn name(p: &Params, a: &Addr) -> Option<&'static str> {
    match *a {
        POOL => Some("pool"),
        VAULT => Some("vault"),
        BURN => Some("burn"),
        _ => (p.dev_share && *a == p.dev_addr).then_some("dev"),
    }
}

/// The sends that wait in this node, the highest fee first.
fn waiting(n: &Node, a: Option<Addr>) -> W<Value> {
    let raws = n.run(Class::Reads, move |c| {
        let of = |e: &&Entry| matches!(&e.tx, Tx::Send(s) if a.is_none_or(|a| a == s.from || a == s.to));
        let mut all: Vec<&Entry> = c.waiting.entries().filter(of).collect();
        all.sort_unstable_by_key(|e| (std::cmp::Reverse(e.fee), e.seq));
        Ok(all.iter().take(100).map(|e| e.raw.clone()).collect::<Vec<_>>())
    })?;
    let height = n.tip().height;
    let mut sends = Vec::new();
    for raw in raws {
        if let Ok(tx @ Tx::Send(s)) = &decode_tx(&n.params, height, &raw) {
            sends.push(obj(vec![
                ("id", hex(&tx.txid(&n.params)).into()),
                ("from", goose1(&s.from)),
                ("to", goose1(&s.to)),
                ("amount", text(s.amount)),
                ("fee", text(s.fee)),
            ]));
        }
    }
    Ok(obj(vec![
        ("ok", true.into()),
        ("height", text(height)),
        ("sends", sends.into()),
    ]))
}

/// One row of `days`: the day, the last block with a line, the sums.
type DayRow = (u64, u64, Sums);

/// What puts the lines of one address in order: height, then the kind's rank, then the place in the block. A page
/// goes on below the key of its last line. The SQL below makes the same key.
fn key(h: u64, rank: u64) -> u64 {
    h << 20 | rank << 16
}

/// Above the key, `next` has the UTC day its first page was read (heights have 26 bits, 60 years of blocks): a list
/// read over midnight goes on with the mined lines it began with.
const READ_DAY: u32 = 46;

/// The first place (`h << 16 | i`, as `sends.k`) that is not below `before` for lines of this rank.
fn below(before: u64, rank: u64) -> u64 {
    let (h, r) = (before >> 20, before >> 16 & 15);
    match rank.cmp(&r) {
        std::cmp::Ordering::Less => (h + 1) << 16,
        std::cmp::Ordering::Equal => h << 16 | before & 0xffff,
        std::cmp::Ordering::Greater => h << 16,
    }
}

/// One page of a list whose rows have their key, newest first, and one row more when there is a next page.
fn page(name: &str, mut all: Vec<(u64, Value)>) -> Value {
    let next = (all.len() > PAGE).then(|| text(all[PAGE - 1].0));
    all.truncate(PAGE);
    obj(vec![
        (name, all.into_iter().map(|r| r.1).collect::<Vec<_>>().into()),
        ("next", next.into()),
    ])
}

impl Shown {
    /// The rows of a query as answers: (the first column, the others by their names). Ids are hex, the other
    /// 32 bytes are addresses, numbers are decimal text.
    fn list(&self, sql: &str, args: &[Sql]) -> R<Vec<(u64, Value)>> {
        let mut out = Vec::new();
        rows(&self.db, sql, args, &mut |r| {
            let mut o = Map::new();
            for i in 1..r.as_ref().column_count() {
                let k = r.as_ref().column_name(i)?;
                let v = match r.get::<_, Sql>(i)? {
                    Sql::Blob(b) if k == "id" => hex(&b).into(),
                    Sql::Blob(_) => goose1(&r.get(i)?),
                    Sql::Text(t) => t.into(),
                    _ => text(r.get::<_, i64>(i)?),
                };
                o.insert(k.into(), v);
            }
            out.push((r.get::<_, i64>(0)? as u64, Value::Object(o)));
            Ok(())
        })?;
        Ok(out)
    }

    /// The first row of such a list, or null.
    fn one(&self, sql: &str, args: &[Sql]) -> R<Value> {
        Ok(self.list(sql, args)?.into_iter().next().map(|r| r.1).into())
    }

    fn when(&self, h: u64) -> R<Value> {
        self.one("SELECT 0, h AS height, time FROM blocks WHERE h=?1", &[int(h)])
    }

    /// Mined and not burned: what the shares of `top` are of.
    fn circulating(&self) -> u64 {
        self.state.mined - self.state.balance(&BURN).min(self.state.mined)
    }

    /// Every address that holds something, locked coins counted: (all of it, the locked part, the address).
    fn holders(&self) -> Vec<(u64, u64, Addr)> {
        let one = |(a, acc): (&Addr, &goose_rules::state::Account)| {
            let l = locked(&self.p, acc, self.at.height);
            (acc.balance + l.0 + l.1, l.0 + l.1, *a)
        };
        self.state
            .accounts()
            .map(one)
            .filter(|x| x.0 > 0 && x.2 != BURN)
            .collect()
    }

    fn overview(&self) -> R<Value> {
        const SUMS: [&str; 6] = ["new", "sends", "sent", "fees", "fees_burned", "fees_to_pool"];
        let mut sums = [0; SUMS.len()];
        rows(
            &self.db,
            &format!("SELECT {} FROM chain", SUMS.join(", ")),
            &[],
            &mut |r| {
                for (i, x) in sums.iter_mut().enumerate() {
                    *x += get_sum(r, i)?;
                }
                Ok(())
            },
        )?;
        let mut v = obj(vec![
            ("id", hex(&self.at.id).into()),
            ("time", text(self.at.time)),
            ("mined", text(self.state.mined)),
            ("burned", text(self.state.balance(&BURN))),
            ("circulating", text(self.circulating())),
            ("max_supply", text(self.p.max_supply)),
            (
                "next_reward",
                text((self.p.max_supply - self.state.mined) / self.p.emission_k),
            ),
            (
                "holders",
                text(self.holders().iter().filter(|h| !is_reserved(&h.2)).count() as u64),
            ),
        ]);
        for (k, x) in SUMS.iter().zip(sums) {
            v[if *k == "new" { "addresses" } else { k }] = text(x);
        }
        Ok(v)
    }

    fn chain_days(&self) -> R<Value> {
        let sql =
            "SELECT day, day*86400 AS day, blocks, sends, sent, fees, burned, active, new, hashes, mined, science \
                   FROM chain ORDER BY day DESC LIMIT ?1";
        let days: Vec<Value> = self
            .list(sql, &[int(DAYS as u64)])?
            .into_iter()
            .rev()
            .map(|r| r.1)
            .collect();
        Ok(obj(vec![("days", days.into())]))
    }

    /// (number, first block, what for) of an address the chain has seen.
    fn seen(&self, a: &Addr) -> R<Option<(i64, u64, i64)>> {
        let mut v = None;
        rows(
            &self.db,
            "SELECT n, h, kind FROM addrs WHERE a=?1",
            &[blob(a)],
            &mut |r| {
                v = Some((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get(2)?));
                Ok(())
            },
        )?;
        Ok(v)
    }

    /// The days of an address, oldest first. They must add up to its balance.
    fn day_rows(&self, a: &Addr, n: i64) -> R<Vec<DayRow>> {
        let mut out: Vec<DayRow> = Vec::new();
        let sql = format!(
            "SELECT day, last, {} FROM days WHERE n=?1 ORDER BY day",
            COLS.join(", ")
        );
        rows(&self.db, &sql, &[n.into()], &mut |r| {
            let mut s: Sums = Default::default();
            for (i, x) in s.iter_mut().enumerate() {
                *x = get_sum(r, 2 + i)?;
            }
            out.push((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64, s));
            Ok(())
        })?;
        if out.iter().map(|r| net(&r.2)).sum::<i128>() != self.state.balance(a) as i128 {
            return Err(Fault(format!(
                "the days of {} do not add up to its balance",
                addr::encode(a)
            )));
        }
        Ok(out)
    }

    fn address(&self, a: &Addr) -> R<Value> {
        let (seen, acc) = (self.seen(a)?, self.state.get(a));
        let l = locked(&self.p, acc, self.at.height);
        let (mut days, mut since, mut last, mut first_from) = (vec![], Value::Null, Value::Null, Value::Null);
        if let Some((n, h, kind)) = seen {
            days = self.day_rows(a, n)?;
            since = self.when(h)?;
            last = self.when(days.last().map_or(h, |d| d.1))?;
            first_from = match kind {
                0 => self.one(
                    "SELECT 0, 'send' AS kind, x.a AS addr, s.id FROM sends s JOIN addrs x ON x.n=s.f \
                     WHERE s.t=?1 AND s.k>=?2 ORDER BY s.k LIMIT 1",
                    &[n.into(), int(h << 16)],
                )?,
                1 => obj(vec![("kind", "mined".into())]),
                2 => obj(vec![("kind", "science".into())]),
                _ => Value::Null,
            };
        }
        let mut v = obj(vec![
            ("addr", goose1(a)),
            ("name", name(&self.p, a).into()),
            ("balance", text(acc.balance)),
            ("locked_pool", text(l.0)),
            ("locked_vault", text(l.1)),
            ("first", since),
            ("last", last),
            ("first_from", first_from),
        ]);
        for (k, i) in [
            ("sends_out", N_OUT),
            ("sends_in", N_IN),
            ("sent", OUT),
            ("received", IN),
            ("fees", OUT_FEES),
            ("mined", MINED),
            ("blocks_mined", BLOCKS),
            ("science_pool", TO_POOL_LOCK),
            ("science_vault", TO_VAULT_LOCK),
            ("unlocked", UNLOCKED),
        ] {
            v[k] = text(days.iter().map(|d| d.2[i]).sum::<i128>());
        }
        Ok(v)
    }

    fn address_days(&self, a: &Addr) -> R<Value> {
        let days = self.seen(a)?.map_or(Ok(vec![]), |s| self.day_rows(a, s.0))?;
        let mut balance = 0;
        let mut out = Vec::new();
        for (day, _, s) in &days {
            balance += net(s);
            // a day that only locked a grant changed nothing here
            if s.iter()
                .enumerate()
                .any(|(k, &x)| x > 0 && k != TO_POOL_LOCK && k != TO_VAULT_LOCK)
            {
                out.push(obj(vec![
                    ("day", text(day * DAY)),
                    ("balance", text(balance)),
                    ("received", text(s[IN])),
                    ("sent", text(s[OUT])),
                    ("fees", text(s[OUT_FEES])),
                    ("mined", text(s[MINED])),
                    ("unlocked", text(s[UNLOCKED])),
                ]));
            }
        }
        out.drain(..out.len().saturating_sub(DAYS));
        Ok(obj(vec![("addr", goose1(a)), ("days", out.into())]))
    }

    /// Sends newest first, those with `n` in the column `of`. `kind` is what a history calls them.
    fn send_rows(&self, kind: &str, of: &str, n: i64, before: u64) -> R<Vec<(u64, Value)>> {
        let sql = format!(
            "SELECT s.k>>16<<20|(s.k&65535), {kind} s.id, s.k>>16 AS height, b.time, \
             x.a AS \"from\", y.a AS \"to\", s.amount, s.fee \
             FROM sends s CROSS JOIN addrs x ON x.n=s.f CROSS JOIN addrs y ON y.n=s.t \
             CROSS JOIN blocks b ON b.h=s.k>>16 \
             WHERE {of}=?1 AND s.k<?2 ORDER BY s.k DESC LIMIT 26"
        );
        self.list(&sql, &[n.into(), int(below(before, 0))])
    }

    fn sends(&self, before: u64) -> R<Value> {
        Ok(page("sends", self.send_rows("", "1", 1, before)?))
    }

    /// Each kind of line is read newest first from its own index, one page of each, and the newest page of them
    /// all is the answer. Null: `before` is of a day whose lines are no longer kept as they were.
    fn history(&self, a: &Addr, kind: &str, before: u64) -> R<Value> {
        let mut out: Vec<(u64, Value)> = Vec::new();
        let want = |k: &str| kind == "all" || kind == k;
        let today = self.at.time / DAY;
        let (read, before) = if before == NO_CURSOR {
            (today, before)
        } else {
            (before >> READ_DAY, before % (1 << READ_DAY))
        };
        let oldest = "SELECT 1 FROM blocks WHERE h=(SELECT MIN(h) FROM states) AND time/86400>?1";
        if first(&self.db, oldest, &[int(read)])?.is_some() {
            return Ok(Value::Null);
        }
        if let Some((n, _, _)) = self.seen(a)? {
            for (k, of) in [("out", "s.f"), ("in", "s.t")] {
                if want(k) {
                    out.extend(self.send_rows(&format!("'{k}' AS kind,"), of, n, before)?);
                }
            }
            // from this day on a mined block has a line of its own
            let own_lines = (read + 1).saturating_sub(LINE_DAYS);
            let since = first(
                &self.db,
                "SELECT MIN(first) FROM chain WHERE day>=?1",
                &[int(own_lines)],
            )?
            .unwrap_or(int(0));
            for (k, of, table, col, rank, since) in [
                ("mined", "mined", "mined", "amount", 5, since),
                ("pool", "science", "grants", "pool", 7, int(0)),
                ("vault", "science", "grants", "vault", 8, int(0)),
            ] {
                if want(of) {
                    let sql = format!(
                        "SELECT l.h<<20|({rank}<<16), '{k}' AS kind, l.h AS height, b.time, l.{col} AS amount \
                         FROM {table} l \
                         CROSS JOIN blocks b ON b.h=l.h WHERE l.n=?1 AND l.h<?2 AND l.h>=?3 AND l.{col}>0 \
                         ORDER BY l.h DESC LIMIT 26"
                    );
                    out.extend(self.list(&sql, &[n.into(), int(below(before, rank).div_ceil(1 << 16)), since])?);
                }
            }
            let enough = out.len() + PAGE;
            for (day, h, s) in self.day_rows(a, n)?.iter().rev() {
                if out.len() > enough {
                    break;
                }
                for (k, rank, i, of) in [
                    ("reward", 1, REWARD, "all"),
                    ("fees", 2, FEES, "all"),
                    ("paid", 3, PAID, "all"),
                    ("mined", 4, MINED, "mined"),
                    ("unlocked", 6, UNLOCKED, "science"),
                ] {
                    if s[i] > 0 && want(of) && (k != "mined" || *day < own_lines) && key(*h, rank) < before {
                        let mut v = self.when(*h)?;
                        (v["kind"], v["amount"], v["day"]) = (k.into(), text(s[i]), text(day * DAY));
                        if k == "mined" {
                            v["blocks"] = text(s[BLOCKS]);
                        }
                        out.push((key(*h, rank), v));
                    }
                }
            }
        }
        out.iter_mut().for_each(|l| l.0 |= read << READ_DAY);
        out.sort_unstable_by_key(|l| std::cmp::Reverse(l.0));
        let mut v = page("lines", out);
        v["addr"] = goose1(a);
        Ok(v)
    }

    fn blocks(&self, before: u64) -> R<Value> {
        let sql = "SELECT h, h AS height, id, time, miner, split AS pool, paid, sends, size, reward, fees FROM blocks \
                   WHERE h<?1 ORDER BY h DESC LIMIT 26";
        let mut all = self.list(sql, &[int(before)])?;
        all.iter_mut().for_each(|(_, v)| v["pool"] = (v["pool"] == "1").into());
        Ok(page("blocks", all))
    }

    /// The miners are read back from the block itself. Null: there is no such block.
    fn block(&self, h: u64) -> R<Value> {
        let sql = "SELECT 0, h AS height, id, reward, to_vault, fees, burned AS fees_burned, to_pool AS fees_to_pool, \
                   pool AS granted_pool, vault AS granted_vault FROM blocks WHERE h=?1";
        let mut v = self.one(sql, &[int(h)])?;
        // (None: it just left the best chain)
        let Some((id, hdr, raw)) = block_at(&self.node, &self.p, h)?.filter(|b| v["id"] == hex(&b.0)) else {
            return Ok(Value::Null);
        };
        let wrong = |e: String| Fault(format!("block {}: {e}", hex(&id)));
        let body = check_body(&self.p, &hdr, &raw).map_err(|e| wrong(e.to_string()))?;
        let number = |k: &str| {
            v[k].as_str()
                .and_then(|x| x.parse::<u64>().ok())
                .ok_or_else(|| wrong(k.into()))
        };
        let (reward, to_vault) = (number("reward")?, number("to_vault")?);
        let paid = miners(&self.p, &hdr, &body, reward);
        let to_pool = reward - dev_part(reward, self.p.dev_share) - to_vault - paid.iter().map(|m| m.1).sum::<u64>();
        v["to_pool"] = text(to_pool);
        v["miners"] = paid
            .iter()
            .map(|(a, x)| obj(vec![("addr", goose1(a)), ("amount", text(*x))]))
            .collect::<Vec<_>>()
            .into();
        Ok(v)
    }

    fn top(&self) -> R<Value> {
        let mut all = self.holders();
        all.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.2.cmp(&b.2)));
        let of = self.circulating().max(1) as u128;
        let one = |(x, locked, a): &(u64, u64, Addr)| {
            let share = *x as u128 * 1_000_000 / of;
            obj(vec![
                ("addr", goose1(a)),
                ("name", name(&self.p, a).into()),
                ("balance", text(x - locked)),
                ("locked", text(*locked)),
                ("share", format!("{}.{:04}", share / 10_000, share % 10_000).into()),
            ])
        };
        Ok(obj(vec![(
            "top",
            all.iter().take(100).map(one).collect::<Vec<_>>().into(),
        )]))
    }
}
