//! The explorer's index (`goosenode --explorer`, INTERFACE §3): what every address of the best chain got
//! and sent, in a file of its own. It follows the store read-only and replays each block with the chain's
//! own rules; the core and its store do not know of it.
//!
//! The lines of a block (mined, sent, unlocked, ...) are worked out from the block and from the locked
//! tranches before and after it, never from a balance. So the check on every block means something: the
//! lines of each address must add up to what its balance did. A difference is a [`Fault`]: the answers
//! stop (net/explorer.rs), the node goes on.
//!
//! One way back serves a restart, a replaced block and a damaged file: the state at the end of each recent
//! UTC day is in the file too. [`Index::back`] takes the newest one whose block is still on the best chain,
//! drops every row above it and replays from there, all in the transaction that ends caught up, so a reader
//! never sees the middle of it.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use goose_rules::bigint::U512;
use goose_rules::block::{check_body, compute_next_state, dev_part, fee_parts};
use goose_rules::codec::{Body, Header, Tx};
use goose_rules::hash::{is_reserved, Addr, BURN, POOL, VAULT};
use goose_rules::params::{Params, REORG_LIMIT};
use goose_rules::state::{state_root, Account, State};
use goose_rules::statefile;
use rusqlite::types::{Type, Value as Sql};
use rusqlite::{params_from_iter, Connection, ErrorCode, OpenFlags, Row};

use crate::chainstats::DAY;
use crate::limits::unit_work;
use crate::store::DB_NAME;
use crate::{Fault, Id};

pub const FILE: &str = "explorer.sqlite3";
const VERSION: i64 = 1;
/// A mined block has a line of its own for this many UTC days, today among them; an older day has one line.
pub const LINE_DAYS: u64 = 7;
/// The state root and the sum of all balances are checked every this many blocks, and on payout days.
const ROOT_EVERY: u64 = 1_000;

/// What an address can get or give, as the columns of `days`.
pub const COLS: [&str; 13] = [
    "got",
    "sent",
    "sent_fees",
    "n_in",
    "n_out",
    "mined",
    "blocks",
    "pool",
    "vault",
    "unlocked",
    "reward",
    "fees",
    "paid",
];
/// Sums of amounts. A coin can be sent many times a day, so a day's can be more than 64 bits hold.
pub type Sums = [i128; COLS.len()];
pub const IN: usize = 0;
pub const OUT: usize = 1;
pub const OUT_FEES: usize = 2;
pub const N_IN: usize = 3;
pub const N_OUT: usize = 4;
pub const MINED: usize = 5;
pub const BLOCKS: usize = 6;
/// A science grant of the goose pool or of the vault: it starts locked, so it is not in [`net`].
pub const TO_POOL_LOCK: usize = 7;
pub const TO_VAULT_LOCK: usize = 8;
pub const UNLOCKED: usize = 9;
/// Only the chain's own addresses: their part of rewards and of fees, and what they paid out.
pub const REWARD: usize = 10;
pub const FEES: usize = 11;
pub const PAID: usize = 12;

/// The chain's own sums of a day, as the columns of `chain`; `active` and `hashes` stand beside them.
pub const CHAIN: [&str; 10] = [
    "blocks",
    "sends",
    "sent",
    "fees",
    "fees_burned",
    "fees_to_pool",
    "burned",
    "mined",
    "science",
    "new",
];
const NEW: usize = 9;

/// What the lines do to the balance.
pub fn net(s: &Sums) -> i128 {
    let sum = |k: &[usize]| k.iter().map(|&i| s[i]).sum::<i128>();
    sum(&[IN, MINED, UNLOCKED, REWARD, FEES]) - sum(&[OUT, OUT_FEES, PAID])
}

/// `sends.k` is height << 16 | place in the block; `addrs.kind` is what an address was first seen for (0 a send,
/// 1 mining, 2 science, 3 the chain's own); `mined` holds the newest days only, `days` holds all of them. The indexes
/// on heights and days are for the rows that go: only they are read.
const SCHEMA: &str = "
CREATE TABLE addrs (n INTEGER PRIMARY KEY, a BLOB NOT NULL UNIQUE, h INTEGER NOT NULL, kind INTEGER NOT NULL);
CREATE TABLE blocks (h INTEGER PRIMARY KEY, id BLOB NOT NULL, time INTEGER NOT NULL, miner BLOB NOT NULL,
    split INTEGER NOT NULL, paid INTEGER NOT NULL, sends INTEGER NOT NULL, size INTEGER NOT NULL,
    reward INTEGER NOT NULL, to_vault INTEGER NOT NULL, fees INTEGER NOT NULL, burned INTEGER NOT NULL,
    to_pool INTEGER NOT NULL, pool INTEGER NOT NULL, vault INTEGER NOT NULL);
CREATE TABLE sends (k INTEGER PRIMARY KEY, id BLOB NOT NULL, f INTEGER NOT NULL, t INTEGER NOT NULL,
    amount INTEGER NOT NULL, fee INTEGER NOT NULL);
CREATE INDEX sends_f ON sends(f);
CREATE INDEX sends_t ON sends(t);
CREATE TABLE mined (n INTEGER, h INTEGER, amount INTEGER NOT NULL, PRIMARY KEY (n, h)) WITHOUT ROWID;
CREATE TABLE grants (n INTEGER, h INTEGER, pool INTEGER NOT NULL, vault INTEGER NOT NULL,
    PRIMARY KEY (n, h)) WITHOUT ROWID;
CREATE INDEX mined_h ON mined(h);
CREATE INDEX grants_h ON grants(h);
CREATE TABLE states (h INTEGER PRIMARY KEY, id BLOB NOT NULL, n INTEGER NOT NULL, data BLOB NOT NULL);
";

type R<T> = Result<T, Fault>;

pub fn f(e: rusqlite::Error) -> Fault {
    Fault(format!("the explorer cannot read or write: {e}"))
}

pub fn read_only(path: &Path) -> R<Connection> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(f)
}

/// A number as SQLite holds it. Every amount fits: the supply is at most 2^56.
pub fn int(x: u64) -> Sql {
    Sql::Integer(x as i64)
}

/// A sum as SQLite holds it: text when it is more than an integer there can be (so its column has no type, which
/// would make a rounded number of the text).
pub fn sum(x: i128) -> Sql {
    i64::try_from(x).map_or_else(|_| x.to_string().into(), Sql::from)
}

/// Reads a [`sum`].
pub fn get_sum(r: &Row, i: usize) -> rusqlite::Result<i128> {
    match r.get(i)? {
        Sql::Text(t) => t
            .parse()
            .map_err(|_| rusqlite::Error::InvalidColumnType(i, t, Type::Text)),
        _ => Ok(r.get::<_, i64>(i)?.into()),
    }
}

pub fn blob(b: &[u8]) -> Sql {
    Sql::Blob(b.to_vec())
}

/// Reads every row of a query.
pub fn rows(db: &Connection, sql: &str, args: &[Sql], each: &mut dyn FnMut(&Row) -> rusqlite::Result<()>) -> R<()> {
    let mut s = db.prepare_cached(sql).map_err(f)?;
    let mut q = s.query(params_from_iter(args)).map_err(f)?;
    while let Some(r) = q.next().map_err(f)? {
        each(r).map_err(f)?;
    }
    Ok(())
}

/// The first column of the first row.
pub fn first(db: &Connection, sql: &str, args: &[Sql]) -> R<Option<Sql>> {
    let mut v = None;
    rows(db, sql, args, &mut |r| {
        v = v.take().or(Some(r.get(0)?));
        Ok(())
    })?;
    Ok(v)
}

/// The id, the header and the body's bytes of the best chain's block at `height`, from the node's store.
pub fn block_at(node: &Connection, p: &Params, height: u64) -> R<Option<(Id, Header, Vec<u8>)>> {
    let mut row: Option<(Id, Vec<u8>, Vec<u8>)> = None;
    let sql = "SELECT h.id, h.raw, o.body FROM best b JOIN headers h ON h.id=b.id \
               JOIN bodies o ON o.id=b.id WHERE b.height=?1";
    rows(node, sql, &[int(height)], &mut |r| {
        row = Some((r.get(0)?, r.get(1)?, r.get(2)?));
        Ok(())
    })?;
    let Some((id, raw, body)) = row else { return Ok(None) };
    let hdr = Header::decode_for(&raw, p.header_format).map_err(|e| Fault(format!("a stored header: {}", e.0)))?;
    Ok(Some((id, hdr, body)))
}

/// What an account still has locked after the block at `h`: in the goose pool's tranches, and in the vault's
/// (each one less what its drip has paid by then, 03 §4 C8).
pub fn locked(p: &Params, a: &Account, h: u64) -> (u64, u64) {
    let left = |&(gross, release): &(u64, u64)| {
        let k = (h + 1).saturating_sub(release).min(p.vault_drip_blocks);
        gross - (gross as u128 * k as u128 / p.vault_drip_blocks as u128) as u64
    };
    (a.vesting.iter().map(|t| t.1).sum(), a.held.iter().map(left).sum())
}

/// Who a block's reward went to and how much each got (03 §4 C1).
pub fn miners(p: &Params, hdr: &Header, body: &Body, reward: u64) -> Vec<(Addr, u64)> {
    let total = goose_rules::block::miners_part(reward, p.dev_share);
    if body.split.is_empty() {
        return vec![(hdr.miner, total)];
    }
    let w: u128 = body.split.iter().map(|m| m.1 as u128).sum();
    let part = |m: &(Addr, u32)| (m.0, (total as u128 * m.1 as u128 / w) as u64);
    body.split.iter().map(part).filter(|m| m.1 > 0).collect()
}

/// The lines of one block, by address, from the block and the states before and after it.
pub fn lines(p: &Params, old: &State, new: &State, hdr: &Header, body: &Body) -> R<BTreeMap<Addr, Sums>> {
    let h = hdr.height;
    let mut out: BTreeMap<Addr, Sums> = BTreeMap::new();
    let mut add = |a: &Addr, k: usize, x: u64| {
        if x > 0 {
            out.entry(*a).or_default()[k] += x as i128;
        }
    };
    for tx in &body.txs {
        let Tx::Send(s) = tx else { continue };
        add(&s.from, OUT, s.amount);
        add(&s.from, OUT_FEES, s.fee);
        add(&s.from, N_OUT, 1);
        add(&s.to, IN, s.amount);
        add(&s.to, N_IN, 1);
        let (pool, dev, burn) = fee_parts(s.fee, p.dev_share);
        for (a, x) in [(&POOL, pool), (&p.dev_addr, dev), (&BURN, burn)] {
            add(a, FEES, x);
        }
    }
    let reward = new.mined - old.mined;
    let dev = dev_part(reward, p.dev_share);
    let pool = (reward - dev) * 3 / 10;
    let mut vault = reward - dev - pool;
    for (a, x) in miners(p, hdr, body, reward) {
        add(&a, MINED, x);
        add(&a, BLOCKS, 1);
        vault -= x;
    }
    for (a, x) in [(&p.dev_addr, dev), (&POOL, pool), (&VAULT, vault)] {
        add(a, REWARD, x);
    }
    // the tranches a payout day adds: a pool one is still whole, a vault one has the newest release
    let mut granted: HashMap<Addr, (u64, u64)> = HashMap::new();
    if h.is_multiple_of(p.day_blocks) {
        for (a, acc) in new.dripping() {
            let g = acc.vesting.last().filter(|t| t.0 == t.1).map_or(0, |t| t.0);
            let v = acc.held.last().filter(|t| t.1 == h + p.hold_blocks).map_or(0, |t| t.0);
            for (k, own, x) in [(TO_POOL_LOCK, &POOL, g), (TO_VAULT_LOCK, &VAULT, v)] {
                add(a, k, x);
                add(own, PAID, x);
            }
            granted.insert(*a, (g, v));
        }
    }
    for (a, acc) in old.dripping() {
        let (was, now) = (locked(p, acc, h - 1), locked(p, new.get(a), h));
        let g = granted.get(a).copied().unwrap_or_default();
        let paid = (was.0 + g.0 + was.1 + g.1).checked_sub(now.0 + now.1);
        add(
            a,
            UNLOCKED,
            paid.ok_or_else(|| Fault(format!("locked coins grew at block {h}")))?,
        );
    }
    Ok(out)
}

/// The lines of every address add up to what its balance did. Gives the sum of them all.
pub fn check(lines: &BTreeMap<Addr, Sums>, old: &State, new: &State) -> R<i128> {
    let mut all = 0;
    for (a, s) in lines {
        if net(s) != new.balance(a) as i128 - old.balance(a) as i128 {
            return Err(Fault(format!(
                "the lines of {} do not add up to its balance",
                crate::addr::encode(a)
            )));
        }
        all += net(s);
    }
    Ok(all)
}

/// One address's row of the day under way.
struct Today {
    n: i64,
    last: u64,
    s: Sums,
    dirty: bool,
}

/// The chain's row of the day under way.
#[derive(Default)]
struct ChainDay {
    first: u64,
    s: [i128; CHAIN.len()],
    hashes: U512,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct At {
    pub height: u64,
    pub id: Id,
    pub time: u64,
}

pub struct Index {
    p: Arc<Params>,
    db: Connection,
    node: Connection,
    pub at: At,
    pub state: Arc<State>,
    /// the balances of all addresses, as the lines have them
    sum: i128,
    /// the newest number given to an address
    n: i64,
    day: HashMap<Addr, Today>,
    chain: ChainDay,
    /// blocks written since the last commit; None: no transaction is open
    pub open: Option<u64>,
}

impl Index {
    /// Opens the index of the store in `dir`, or makes it. A file that is damaged or of another version is thrown
    /// away and made again. One that is busy or cannot be read just now is not: that is an error, to be tried again.
    pub fn open(p: Arc<Params>, dir: &Path) -> R<Index> {
        Index::at(p.clone(), dir).or_else(|e| {
            if !useless(&dir.join(FILE)) {
                return Err(e);
            }
            for end in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(dir.join(format!("{FILE}{end}")));
            }
            Index::at(p, dir)
        })
    }

    fn at(p: Arc<Params>, dir: &Path) -> R<Index> {
        let node = read_only(&dir.join(DB_NAME))?;
        let db = Connection::open(dir.join(FILE)).map_err(f)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA journal_size_limit=16777216;")
            .map_err(f)?;
        if first(&db, "SELECT 1 FROM sqlite_master", &[])?.is_none() {
            let cols = |c: &[&str]| c.join(" NOT NULL, ") + " NOT NULL";
            db.execute_batch(&format!(
                "BEGIN; {SCHEMA}
                 CREATE TABLE days (n INTEGER, day INTEGER, last INTEGER NOT NULL, {},
                     PRIMARY KEY (n, day)) WITHOUT ROWID;
                 CREATE INDEX days_day ON days(day);
                 CREATE TABLE chain (day INTEGER PRIMARY KEY, first INTEGER NOT NULL, active INTEGER NOT NULL,
                     hashes TEXT NOT NULL, {});
                 PRAGMA user_version={VERSION}; COMMIT;",
                cols(&COLS),
                cols(&CHAIN)
            ))
            .map_err(f)?;
        } else if first(&db, "PRAGMA user_version", &[])? != Some(VERSION.into()) {
            return Err(Fault("the explorer's file is of another version".into()));
        }
        let mut ix = Index {
            state: Arc::new(p.first_state()),
            at: At {
                height: p.genesis_height,
                id: p.chain_id(),
                time: 0,
            },
            p,
            db,
            node,
            sum: 0,
            n: 0,
            day: HashMap::new(),
            chain: ChainDay::default(),
            open: None,
        };
        ix.back()?;
        Ok(ix)
    }

    fn run(&self, sql: &str, args: &[Sql]) -> R<()> {
        self.db
            .prepare_cached(sql)
            .and_then(|mut s| s.execute(params_from_iter(args)))
            .map(|_| ())
            .map_err(f)
    }

    fn begin(&mut self) -> R<()> {
        if self.open.is_none() {
            self.db.execute_batch("BEGIN IMMEDIATE").map_err(f)?;
            self.open = Some(0);
        }
        Ok(())
    }

    /// Writes what is open. A reader sees all of it at once.
    pub fn commit(&mut self) -> R<()> {
        self.write_day()?;
        self.db.execute_batch("COMMIT").map_err(f)?;
        self.open = None;
        Ok(())
    }

    /// Back to the newest kept state that is still on the best chain and still the last of its UTC day there,
    /// or to the first block. Whole days go, so the rows of the days that stay are as they were.
    fn back(&mut self) -> R<()> {
        self.begin()?;
        let p = self.p.clone();
        let mut base = (
            At {
                height: p.genesis_height,
                id: p.chain_id(),
                time: 0,
            },
            0,
            None,
        );
        let mut kept: Vec<(u64, Id, i64)> = Vec::new();
        rows(&self.db, "SELECT h, id, n FROM states ORDER BY h DESC", &[], &mut |r| {
            kept.push((r.get::<_, i64>(0)? as u64, r.get(1)?, r.get(2)?));
            Ok(())
        })?;
        for (h, id, n) in kept {
            let Some((_, hdr, _)) = block_at(&self.node, &p, h)?.filter(|b| b.0 == id) else {
                continue;
            };
            if !block_at(&self.node, &p, h + 1)?.is_some_and(|b| b.1.time / DAY > hdr.time / DAY) {
                continue;
            }
            let Some(Sql::Blob(data)) = first(&self.db, "SELECT data FROM states WHERE h=?1", &[int(h)])? else {
                continue;
            };
            if let Ok((s, height)) = statefile::read_state(&p, &data, Some(&hdr.state_root)) {
                if height == hdr.height {
                    base = (
                        At {
                            height,
                            id,
                            time: hdr.time,
                        },
                        n,
                        Some(s),
                    );
                    break;
                }
            }
        }
        let (at, n, state) = base;
        let (h, day) = (
            at.height as i64,
            if state.is_some() { (at.time / DAY) as i64 } else { -1 },
        );
        self.run("DELETE FROM sends WHERE k>=?1", &[((h + 1) << 16).into()])?;
        self.run("DELETE FROM addrs WHERE n>?1", &[n.into()])?;
        for t in ["blocks", "mined", "grants", "states"] {
            self.run(&format!("DELETE FROM {t} WHERE h>?1"), &[h.into()])?;
        }
        for t in ["days", "chain"] {
            self.run(&format!("DELETE FROM {t} WHERE day>?1"), &[day.into()])?;
        }
        self.state = Arc::new(state.unwrap_or_else(|| p.first_state()));
        self.sum = balances(&self.state);
        self.n = n;
        self.at = at;
        self.day.clear();
        self.chain = ChainDay::default();
        Ok(())
    }

    /// One block on, or back when the best chain left the block this index is at. False: caught up.
    pub fn step(&mut self) -> R<bool> {
        match block_at(&self.node, &self.p, self.at.height + 1)? {
            Some((id, hdr, body)) if hdr.prev == self.at.id && self.day_can_start(&hdr) => {
                self.apply(id, &hdr, &body)?
            }
            None if self.on_best()? => return Ok(false),
            _ => self.back()?,
        }
        Ok(true)
    }

    /// Right after [`Index::back`] no day is under way, so the next block must begin one (the best chain may have
    /// changed since).
    fn day_can_start(&self, next: &Header) -> bool {
        self.chain.first > 0 || self.at.height == self.p.genesis_height || next.time / DAY > self.at.time / DAY
    }

    fn on_best(&self) -> R<bool> {
        let id = first(
            &self.node,
            "SELECT id FROM best WHERE height=?1",
            &[int(self.at.height)],
        )?;
        Ok(id == Some(blob(&self.at.id)))
    }

    fn apply(&mut self, id: Id, hdr: &Header, raw: &[u8]) -> R<()> {
        let p = self.p.clone();
        let h = hdr.height;
        let wrong = |e: String| Fault(format!("block {h}: {e}"));
        let body = check_body(&p, hdr, raw).map_err(|e| wrong(e.to_string()))?;
        self.begin()?;
        if self.chain.first > 0 && hdr.time / DAY > self.at.time / DAY {
            self.end_day()?;
        }
        let old = self.state.clone();
        let (new, _) = compute_next_state(&p, &old, hdr, &body, false).map_err(|e| wrong(e.to_string()))?;
        let lines = lines(&p, &old, &new, hdr, &body)?;
        self.sum += check(&lines, &old, &new).map_err(|e| wrong(e.0))?;
        if h.is_multiple_of(ROOT_EVERY) || h.is_multiple_of(p.day_blocks) {
            // an address that no line touched must not have changed either
            if self.sum != balances(&new) {
                return Err(wrong("the lines do not add up to all balances".into()));
            }
            if state_root(&p, &new) != hdr.state_root {
                return Err(wrong("the replayed state does not have the root of the header".into()));
            }
        }

        if self.chain.first == 0 {
            self.chain.first = h;
        }
        let mut all: Sums = Default::default();
        for (a, s) in &lines {
            let n = match self.day.get(a) {
                Some(t) => t.n,
                None => self.number(a, s, h)?,
            };
            if s[MINED] > 0 {
                self.run(
                    "INSERT INTO mined VALUES (?1, ?2, ?3)",
                    &[n.into(), int(h), sum(s[MINED])],
                )?;
            }
            if s[TO_POOL_LOCK] + s[TO_VAULT_LOCK] > 0 {
                let v = [n.into(), int(h), sum(s[TO_POOL_LOCK]), sum(s[TO_VAULT_LOCK])];
                self.run("INSERT INTO grants VALUES (?1, ?2, ?3, ?4)", &v)?;
            }
            let t = self.day.entry(*a).or_insert(Today {
                n,
                last: h,
                s: Default::default(),
                dirty: true,
            });
            (t.last, t.dirty) = (h, true);
            for i in 0..s.len() {
                t.s[i] += s[i];
                all[i] += s[i];
            }
        }
        for (i, tx) in body.txs.iter().enumerate() {
            let Tx::Send(s) = tx else { continue };
            let (from, to) = (self.day[&s.from].n, self.day[&s.to].n);
            let v = [
                int(h << 16 | i as u64),
                blob(&tx.txid(&p)),
                from.into(),
                to.into(),
                int(s.amount),
                int(s.fee),
            ];
            self.run("INSERT INTO sends VALUES (?1, ?2, ?3, ?4, ?5, ?6)", &v)?;
        }
        let own = |a: &Addr, k: usize| lines.get(a).map_or(0, |s| s[k]);
        let (reward, fees_burned, fees_to_pool) = ((new.mined - old.mined).into(), own(&BURN, FEES), own(&POOL, FEES));
        self.run(
            "INSERT INTO blocks VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            &[
                int(h),
                blob(&id),
                int(hdr.time),
                blob(&hdr.miner),
                int(!body.split.is_empty() as u64),
                sum(all[BLOCKS]),
                sum(all[N_OUT]),
                int((p.header_len() + raw.len()) as u64),
                sum(reward),
                sum(own(&VAULT, REWARD)),
                sum(all[OUT_FEES]),
                sum(fees_burned),
                sum(fees_to_pool),
                sum(all[TO_POOL_LOCK]),
                sum(all[TO_VAULT_LOCK]),
            ],
        )?;
        let burned = fees_burned + own(&BURN, IN);
        let science = all[TO_POOL_LOCK] + all[TO_VAULT_LOCK];
        let day = [
            1,
            all[N_OUT],
            all[OUT],
            all[OUT_FEES],
            fees_burned,
            fees_to_pool,
            burned,
            reward,
            science,
        ];
        for (sum, x) in self.chain.s.iter_mut().zip(day) {
            *sum += x;
        }
        self.chain.hashes = self.chain.hashes.add(&unit_work(&hdr.target));
        self.state = Arc::new(new);
        self.at = At {
            height: h,
            id,
            time: hdr.time,
        };
        self.open = self.open.map(|n| n + 1);
        Ok(())
    }

    /// The number of an address, a new one when this block is the first that touches it.
    fn number(&mut self, a: &Addr, s: &Sums, h: u64) -> R<i64> {
        if let Some(Sql::Integer(n)) = first(&self.db, "SELECT n FROM addrs WHERE a=?1", &[blob(a)])? {
            return Ok(n);
        }
        self.n += 1;
        self.chain.s[NEW] += !is_reserved(a) as i128;
        let seen_for = [s[N_IN] + s[N_OUT], s[MINED], s[TO_POOL_LOCK] + s[TO_VAULT_LOCK]];
        let kind = seen_for.iter().position(|&x| x > 0).unwrap_or(3);
        self.run(
            "INSERT INTO addrs VALUES (?1, ?2, ?3, ?4)",
            &[self.n.into(), blob(a), int(h), int(kind as u64)],
        )?;
        Ok(self.n)
    }

    /// The rows of the day under way, as they are now.
    fn write_day(&mut self) -> R<()> {
        if self.chain.first == 0 {
            return Ok(());
        }
        let marks = |n: usize| vec!["?"; n].join(", ");
        let day = self.at.time / DAY;
        let active = self
            .day
            .iter()
            .filter(|(a, t)| !is_reserved(a) && t.s[N_IN] + t.s[N_OUT] > 0)
            .count() as u64;
        let mut row = vec![
            int(day),
            int(self.chain.first),
            int(active),
            self.chain.hashes.to_decimal().into(),
        ];
        row.extend(self.chain.s.map(sum));
        self.run(
            &format!("INSERT OR REPLACE INTO chain VALUES ({})", marks(row.len())),
            &row,
        )?;
        let sql = format!("INSERT OR REPLACE INTO days VALUES ({})", marks(3 + COLS.len()));
        for t in self.day.values().filter(|t| t.dirty) {
            let mut row = vec![t.n.into(), int(day), int(t.last)];
            row.extend(t.s.map(sum));
            self.run(&sql, &row)?;
        }
        self.day.values_mut().for_each(|t| t.dirty = false);
        Ok(())
    }

    /// The first block of a new UTC day is next: the day's rows are done, and its last state is kept. States
    /// that no reorganisation can ask for go, and so do the per-block mined rows that no kept state needs.
    fn end_day(&mut self) -> R<()> {
        self.write_day()?;
        self.day.clear();
        self.chain = ChainDay::default();
        let h = self.at.height;
        let data = statefile::write_state(&self.p, &self.state, h).map_err(Fault)?;
        self.run(
            "INSERT INTO states VALUES (?1, ?2, ?3, ?4)",
            &[int(h), blob(&self.at.id), self.n.into(), Sql::Blob(data)],
        )?;
        self.run(
            "DELETE FROM states WHERE h<(SELECT MAX(h) FROM states WHERE h<=?1)",
            &[int(h.saturating_sub(REORG_LIMIT))],
        )?;
        self.run(
            "DELETE FROM mined WHERE h<(SELECT MIN(first) FROM chain WHERE day>\
             (SELECT time FROM blocks WHERE h=(SELECT MIN(h) FROM states))/86400-?1)",
            &[int(LINE_DAYS)],
        )
    }
}

/// Whether the index's file is damaged or of another version, asked only when it did not open: all of it is read.
fn useless(file: &Path) -> bool {
    let look = |db: Connection| -> rusqlite::Result<bool> {
        let said: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        Ok(said != "ok" || db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? != VERSION)
    };
    let damaged = |e: rusqlite::Error| {
        matches!(
            e.sqlite_error_code(),
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
        )
    };
    Connection::open(file).and_then(look).unwrap_or_else(damaged)
}

fn balances(s: &State) -> i128 {
    s.accounts().map(|(_, a)| a.balance as i128).sum()
}
