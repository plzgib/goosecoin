//! What the pool keeps on disk (brief PP-5, mine/poolstore.py): the window of the last accepted
//! shares and the count of blocks found, in a sqlite file of the pool's own, `pool.sqlite3`, with
//! the same schema as the Python reference. Every accepted share is one committed transaction (WAL,
//! `synchronous=NORMAL`: a killed process loses nothing that was committed).

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use goose_rules::hash::Addr;

use crate::Fault;

pub const DB_NAME: &str = "pool.sqlite3";
pub const SCHEMA: u32 = 1;

const SQL: &str = "CREATE TABLE meta (k TEXT PRIMARY KEY, v BLOB NOT NULL);
CREATE TABLE shares (seq INTEGER PRIMARY KEY AUTOINCREMENT, addr BLOB NOT NULL, t INTEGER NOT NULL);";

/// Rust node addition (`GET /pool/stats`): what each miner did on each UTC day. Created when it is missing,
/// so a pool file made before it opens as before; the schema number stays 1 and the Python reference,
/// which does not read this table, can still open the file.
const SQL_DAYS: &str = "CREATE TABLE IF NOT EXISTS miner_days (
    addr BLOB NOT NULL, day INTEGER NOT NULL,
    shares INTEGER NOT NULL DEFAULT 0, blocks INTEGER NOT NULL DEFAULT 0, active INTEGER NOT NULL DEFAULT 0,
    last INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (addr, day)) WITHOUT ROWID;";

/// Rust node addition (`GET /pool/stats`): the pool's work, shares and blocks by UTC hour (kept 8 days; `expected`
/// is the blocks the shares were worth) and the newest blocks it found (kept 200; `effort` is the blocks worth of
/// shares since the block before). Created when missing; the Python reference does not read them.
const SQL_HISTORY: &str = "CREATE TABLE IF NOT EXISTS pool_hours (
    hour INTEGER PRIMARY KEY, shares INTEGER NOT NULL DEFAULT 0, work REAL NOT NULL DEFAULT 0,
    blocks INTEGER NOT NULL DEFAULT 0, expected REAL NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS pool_blocks (
    seq INTEGER PRIMARY KEY AUTOINCREMENT, height INTEGER NOT NULL, t INTEGER NOT NULL, addr BLOB NOT NULL,
    effort REAL NOT NULL, reward INTEGER NOT NULL);";

pub const DAY: u64 = 86_400;
pub const HOUR: u64 = 3_600;
/// Hours of `pool_hours` kept (8 days) and blocks of `pool_blocks` kept.
const HOURS_KEPT: u64 = 8 * 24;
const BLOCKS_KEPT: i64 = 200;
/// What `StatsRead` returns: the hours back from now (24 hours with the current one) and the newest blocks.
const HOURS_READ: u64 = 23;
const BLOCKS_READ: i64 = 10;

/// A block the pool found: its height and the reward of the block (base units).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockInfo {
    pub height: u64,
    pub reward: u64,
}

/// One hour of the pool's work: the hour number (UTC, seconds / 3600), accepted shares, hashes of work, blocks
/// found and the blocks those shares were worth.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HourRow {
    pub hour: u64,
    pub shares: u64,
    pub work: f64,
    pub blocks: u64,
    pub expected: f64,
}

/// A block the pool found, newest first in `StatsRead::recent`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockRow {
    pub height: u64,
    pub t: u64,
    pub addr: Addr,
    pub effort: f64,
    pub reward: u64,
}

/// One miner's totals: shares, blocks and seconds of work for today, the last 7 UTC days (today
/// included) and all time, and the time of its last share.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MinerTotals {
    pub addr: Addr,
    pub shares: [u64; 3], // day, week, all
    pub blocks: [u64; 3], // day, week, all
    pub active: [u64; 3], // seconds with a share coming in
    pub last: u64,
}

/// What the vault set aside on the last payout day the pool saw (issue 147): the block's height and time, and the
/// base units that moved from the vault into held tranches (0: no payout that day).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VaultNote {
    pub height: u64,
    pub time: u64,
    pub set_aside: u64,
}

fn f(e: rusqlite::Error) -> Fault {
    Fault(format!("the pool's file: {e}"))
}

pub struct PoolStore {
    window: i64,
    pub path: PathBuf,
    db: Connection,
}

fn open_immutable_uri(path: &Path) -> Result<Connection, rusqlite::Error> {
    let Some(s) = path.to_str() else {
        return Err(rusqlite::Error::InvalidPath(path.to_path_buf()));
    };
    // Only normalize path separators on Windows; on Unix a backslash is a literal filename character
    // and must never be rewritten into `/` (which could alias preflight onto a different path).
    #[cfg(windows)]
    let norm = s.replace('\\', "/");
    #[cfg(not(windows))]
    let norm = s;
    let mut enc = String::with_capacity(norm.len() + 32);
    for ch in norm.chars() {
        match ch {
            '%' => enc.push_str("%25"),
            '?' => enc.push_str("%3F"),
            '#' => enc.push_str("%23"),
            #[cfg(not(windows))]
            '\\' => enc.push_str("%5C"),
            _ => enc.push(ch),
        }
    }
    #[cfg(windows)]
    let uri = if enc.starts_with('/') || enc.as_bytes().get(1) != Some(&b':') {
        format!("file:{enc}?immutable=1")
    } else {
        format!("file:/{enc}?immutable=1")
    };
    #[cfg(not(windows))]
    let uri = format!("file:{enc}?immutable=1");
    Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

fn inspect_schema(ro: &Connection, chain_id: &[u8]) -> Result<(bool, bool), Fault> {
    let bad = |e: rusqlite::Error| Fault(format!("the pool's file cannot be read: {e}"));
    let has_meta: bool = ro
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta' LIMIT 1", [], |_| Ok(()))
        .optional()
        .map_err(bad)?
        .is_some();
    let has_shares: bool = ro
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='shares' LIMIT 1", [], |_| Ok(()))
        .optional()
        .map_err(bad)?
        .is_some();
    let has_any_object: bool = ro
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE lower(substr(name, 1, 7)) != 'sqlite_' LIMIT 1",
            [],
            |_| Ok(()),
        )
        .optional()
        .map_err(bad)?
        .is_some();
    if !has_meta && has_any_object {
        return Err(Fault("the pool's file belongs to another chain or another schema".into()));
    }
    if has_meta {
        if !has_shares {
            return Err(Fault("the pool's file belongs to another chain or another schema".into()));
        }
        let ro_get = |k: &str| -> Result<Option<Vec<u8>>, Fault> {
            ro.query_row("SELECT v FROM meta WHERE k=?", [k], |r| r.get::<_, Vec<u8>>(0))
                .optional()
                .map_err(bad)
        };
        if ro_get("chain_id")?.as_deref() != Some(chain_id)
            || ro_get("schema")?.as_deref() != Some(SCHEMA.to_string().as_bytes())
        {
            return Err(Fault("the pool's file belongs to another chain or another schema".into()));
        }
    }
    Ok((has_meta, has_any_object))
}

fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// Validates an existing non-empty SQLite database without mutating it or creating `-shm` sidecars in
/// `data_dir`. Uses zero-sidecar `immutable=1` when no `-wal`/`-journal` exists and the path is valid UTF-8;
/// otherwise copies `(db, sidecars)` (bounded to 16 MiB) into a private UTF-8 scratch directory to inspect
/// read-only without ever touching `data_dir`.
fn preflight_existing_db(path: &Path, chain_id: &[u8]) -> Result<bool, Fault> {
    let bad = |e: rusqlite::Error| Fault(format!("the pool's file cannot be read: {e}"));
    let wal_sidecar = sidecar_path(path, "-wal");
    let journal_sidecar = sidecar_path(path, "-journal");
    let has_wal = wal_sidecar.exists() && std::fs::metadata(&wal_sidecar).is_ok_and(|m| m.len() > 0);
    let has_journal = journal_sidecar.exists() && std::fs::metadata(&journal_sidecar).is_ok_and(|m| m.len() > 0);

    // Use zero-sidecar immutable read ONLY when no uncheckpointed WAL or rollback journal exists beside
    // the database and the path can be encoded as a SQLite URI.
    if !has_wal && !has_journal {
        if let Ok(ro) = open_immutable_uri(path) {
            let (has_meta, _) = inspect_schema(&ro, chain_id)?;
            return Ok(has_meta);
        }
    }
    const MAX_PREFLIGHT_COPY: u64 = 16 << 20;
    let db_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(u64::MAX);
    let wal_len = if has_wal {
        std::fs::metadata(&wal_sidecar).map(|m| m.len()).unwrap_or(u64::MAX)
    } else {
        0
    };
    let jrn_len = if has_journal {
        std::fs::metadata(&journal_sidecar).map(|m| m.len()).unwrap_or(u64::MAX)
    } else {
        0
    };
    if db_len.saturating_add(wal_len).saturating_add(jrn_len) > MAX_PREFLIGHT_COPY {
        return Err(Fault("the pool's file has an uncheckpointed journal and cannot be validated safely".into()));
    }
    // Create a fresh scratch directory atomically with `create` (never `create_dir_all`) and mode 0700
    // on Unix so a pre-existing directory in a shared temp folder can never be reused or hijacked.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_base = std::env::temp_dir();
    let scratch = {
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut dir_builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir_builder.mode(0o700);
        }
        let mut attempts = 0u32;
        loop {
            let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let cand = tmp_base.join(format!("goose-pool-preflight-{}-{nanos}-{n}", std::process::id()));
            match dir_builder.create(&cand) {
                Ok(()) => break cand,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempts < 128 => {
                    attempts += 1;
                }
                Err(e) => return Err(Fault(format!("the pool's file cannot be read: {e}"))),
            }
        }
    };
    let res = (|| -> Result<bool, Fault> {
        let dst = scratch.join(DB_NAME);
        std::fs::copy(path, &dst).map_err(|e| Fault(format!("the pool's file cannot be read: {e}")))?;
        if has_wal {
            std::fs::copy(&wal_sidecar, sidecar_path(&dst, "-wal"))
                .map_err(|e| Fault(format!("the pool's file cannot be read: {e}")))?;
        }
        if has_journal {
            std::fs::copy(&journal_sidecar, sidecar_path(&dst, "-journal"))
                .map_err(|e| Fault(format!("the pool's file cannot be read: {e}")))?;
        }
        let ro = Connection::open_with_flags(&dst, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .map_err(bad)?;
        let (has_meta, _) = inspect_schema(&ro, chain_id)?;
        Ok(has_meta)
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    res
}

impl PoolStore {
    pub fn open(data_dir: &Path, chain_id: &[u8], window: usize) -> Result<PoolStore, Fault> {
        std::fs::create_dir_all(data_dir).map_err(|e| Fault(format!("the pool's folder: {e}")))?;
        let path = data_dir.join(DB_NAME);
        let fresh = !path.exists() || std::fs::metadata(&path).is_ok_and(|m| m.len() == 0);
        let bad = |e: rusqlite::Error| Fault(format!("the pool's file cannot be read: {e}"));
        // the file is checked read-only before this store opens it read/write or switches it to WAL: a file
        // of another chain or schema (tables, views, triggers, indexes without valid pool meta+shares) is
        // refused without mutating it or creating sidecars. Idea from SidGrip, community PR #74; the node's
        // own store already checked first.
        let has_meta = if !fresh { preflight_existing_db(&path, chain_id)? } else { false };
        let db = Connection::open(&path).map_err(bad)?;
        let s = PoolStore {
            window: window as i64,
            path,
            db,
        };
        s.db.pragma_update(None, "journal_mode", "WAL").map_err(bad)?;
        s.db.pragma_update(None, "synchronous", "NORMAL").map_err(bad)?;
        if !has_meta {
            // Create the core tables and initial identity rows in one transaction so an interrupted
            // first open cannot leave an empty `meta` table that later opens permanently refuse.
            s.db.execute_batch("BEGIN IMMEDIATE;").map_err(bad)?;
            let init = (|| -> Result<(), Fault> {
                s.db.execute_batch(SQL).map_err(bad)?;
                s.put("schema", SCHEMA.to_string().as_bytes())?;
                s.put("chain_id", chain_id)?;
                s.put("blocks", b"0")?;
                s.db.execute_batch("COMMIT;").map_err(bad)?;
                Ok(())
            })();
            if let Err(e) = init {
                let _ = s.db.execute_batch("ROLLBACK;");
                return Err(e);
            }
        }
        s.db.execute_batch(SQL_DAYS).map_err(bad)?;
        s.db.execute_batch(SQL_HISTORY).map_err(bad)?;
        Ok(s)
    }

    fn get(&self, k: &str) -> Result<Option<Vec<u8>>, Fault> {
        self.db
            .query_row("SELECT v FROM meta WHERE k=?", [k], |r| r.get::<_, Vec<u8>>(0))
            .optional()
            .map_err(f)
    }

    fn put(&self, k: &str, v: &[u8]) -> Result<(), Fault> {
        self.db
            .execute("INSERT OR REPLACE INTO meta(k, v) VALUES (?, ?)", params![k, v])
            .map_err(f)?;
        Ok(())
    }

    /// The last payout day noted by the pool, one text `height:time:set_aside` in `meta` (own write, outside
    /// `add_share`'s transaction). A value that does not parse reads as none.
    pub fn put_vault_last(&self, n: &VaultNote) -> Result<(), Fault> {
        self.put(
            "vault_last",
            format!("{}:{}:{}", n.height, n.time, n.set_aside).as_bytes(),
        )
    }

    pub fn get_vault_last(&self) -> Result<Option<VaultNote>, Fault> {
        let Some(v) = self.get("vault_last")? else {
            return Ok(None);
        };
        let text = String::from_utf8(v).unwrap_or_default();
        let mut it = text.split(':').map(|x| x.parse::<u64>());
        Ok(match (it.next(), it.next(), it.next(), it.next()) {
            (Some(Ok(height)), Some(Ok(time)), Some(Ok(set_aside)), None) => Some(VaultNote {
                height,
                time,
                set_aside,
            }),
            _ => None,
        })
    }

    fn blocks(&self) -> Result<u64, Fault> {
        match self.get("blocks")? {
            None => Ok(0),
            Some(v) => String::from_utf8(v)
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| Fault("the pool's file is damaged: the count of blocks".into())),
        }
    }

    /// ([(seq, addr)] oldest first, blocks found).
    pub fn load(&self) -> Result<(Vec<(i64, Addr)>, u64), Fault> {
        let mut st = self
            .db
            .prepare("SELECT seq, addr FROM shares ORDER BY seq DESC LIMIT ?")
            .map_err(f)?;
        let mut rows: Vec<(i64, Addr)> = st
            .query_map([self.window], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .map_err(f)?
            .map(|r| {
                let (s, a) = r.map_err(f)?;
                let a = <[u8; 32]>::try_from(a.as_slice())
                    .map_err(|_| Fault("the pool's file is damaged: an address".into()))?;
                Ok((s, a))
            })
            .collect::<Result<_, Fault>>()?;
        rows.reverse();
        Ok((rows, self.blocks()?))
    }

    /// One transaction: the share in, what fell out of the window gone, the block count when the share made a
    /// block, and the history of `/pool/stats`: the hour's work (`work` hashes, `expected` blocks' worth of the
    /// share), the blocks worth of shares since the last block (`round_exp`, in `meta`) and, for a block, its row
    /// with that effort. Returns the share's sequence number.
    /// `active` is the seconds this share adds to the miner's time at work.
    pub fn add_share(
        &mut self,
        addr: &Addr,
        t: u64,
        block: Option<BlockInfo>,
        active: u64,
        work: f64,
        expected: f64,
    ) -> Result<i64, Fault> {
        let window = self.window;
        let n = if block.is_some() { self.blocks()? + 1 } else { 0 };
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(f)?;
        tx.execute(
            "INSERT INTO shares(addr, t) VALUES (?, ?)",
            params![&addr[..], t as i64],
        )
        .map_err(f)?;
        let seq = tx.last_insert_rowid();
        tx.execute("DELETE FROM shares WHERE seq <= ?", [seq - window])
            .map_err(f)?;
        tx.execute(
            "INSERT INTO miner_days(addr, day, shares, blocks, active, last) VALUES (?, ?, 1, ?, ?, ?)
             ON CONFLICT(addr, day) DO UPDATE SET shares = shares + 1, blocks = blocks + excluded.blocks,
             active = active + excluded.active, last = MAX(last, excluded.last)",
            params![
                &addr[..],
                (t / DAY) as i64,
                block.is_some() as i64,
                active as i64,
                t as i64
            ],
        )
        .map_err(f)?;
        if block.is_some() {
            tx.execute(
                "INSERT OR REPLACE INTO meta(k, v) VALUES ('blocks', ?)",
                [n.to_string().into_bytes()],
            )
            .map_err(f)?;
        }
        let hour = t / HOUR;
        tx.execute(
            "INSERT INTO pool_hours(hour, shares, work, blocks, expected) VALUES (?, 1, ?, ?, ?)
             ON CONFLICT(hour) DO UPDATE SET shares = shares + 1, work = work + excluded.work,
             blocks = blocks + excluded.blocks, expected = expected + excluded.expected",
            params![hour as i64, work, block.is_some() as i64, expected],
        )
        .map_err(f)?;
        let round: f64 = tx
            .query_row("SELECT v FROM meta WHERE k = 'round_exp'", [], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .optional()
            .map_err(f)?
            .and_then(|v| String::from_utf8(v).ok()?.parse::<f64>().ok())
            .filter(|x| x.is_finite() && *x >= 0.0)
            .unwrap_or(0.0)
            + expected;
        // a block closes the round: its effort is the round's blocks worth, the next round starts at 0
        let keep = if let Some(b) = block {
            tx.execute(
                "INSERT INTO pool_blocks(height, t, addr, effort, reward) VALUES (?, ?, ?, ?, ?)",
                params![b.height as i64, t as i64, &addr[..], round, b.reward as i64],
            )
            .map_err(f)?;
            0.0
        } else {
            round
        };
        tx.execute(
            "INSERT OR REPLACE INTO meta(k, v) VALUES ('round_exp', ?)",
            [keep.to_string().into_bytes()],
        )
        .map_err(f)?;
        tx.execute(
            "DELETE FROM pool_hours WHERE hour < ?",
            [(hour.saturating_sub(HOURS_KEPT)) as i64],
        )
        .map_err(f)?;
        tx.execute(
            "DELETE FROM pool_blocks WHERE seq <= (SELECT MAX(seq) FROM pool_blocks) - ?",
            [BLOCKS_KEPT],
        )
        .map_err(f)?;
        tx.commit().map_err(f)?;
        Ok(seq)
    }

    /// The blocks worth of shares since the pool's last block.
    pub fn round_exp(&self) -> f64 {
        self.get("round_exp")
            .ok()
            .flatten()
            .and_then(|v| String::from_utf8(v).ok()?.parse().ok())
            .unwrap_or(0.0)
    }

    pub fn check(&self) -> bool {
        self.db
            .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .is_ok_and(|s| s == "ok")
    }

    /// A handle for reading the numbers of `/pool/stats` on a connection of its own, so that the scans
    /// run outside the pool's lock.
    pub fn reader(&self) -> StatsReader {
        StatsReader {
            path: self.path.clone(),
            dev_share: true,
        }
    }
}

/// Reads `miner_days` on its own connection (WAL: it does not wait for the pool's writes).
pub struct StatsReader {
    path: PathBuf,
    /// DEV_SHARE of the network (06 §1): the miners' part of a reward is 20% after the dev wallet's 1%, or 20%.
    dev_share: bool,
}

impl StatsReader {
    /// The same reader for a network with or without the dev share (goosecoin-main has none).
    pub fn with_dev_share(mut self, dev_share: bool) -> StatsReader {
        self.dev_share = dev_share;
        self
    }
}

pub struct StatsRead {
    pub shares: [u64; 3],
    pub blocks: [u64; 3],
    pub miners_all: u64,
    pub miners: Vec<MinerTotals>,
    /// The hours from 24 hours back to now that have shares, oldest first.
    pub hours: Vec<HourRow>,
    /// The newest blocks, newest first.
    pub recent: Vec<BlockRow>,
    /// Blocks the pool found on today's UTC day, the sum of their rewards and of the miners' part of each
    /// (per block, as the chain splits it: (r - r/100)/5, or r/5 without the dev share).
    pub today: (u64, u64, u64),
}

impl StatsReader {
    pub fn read(&self, now: u64, limit: usize) -> Result<StatsRead, Fault> {
        let db = Connection::open(&self.path).map_err(f)?;
        db.busy_timeout(std::time::Duration::from_secs(2)).map_err(f)?;
        let (shares, blocks) = pool_totals(&db, now)?;
        Ok(StatsRead {
            shares,
            blocks,
            miners_all: miner_count(&db)?,
            miners: miner_totals(&db, now, limit)?,
            hours: hour_rows(&db, now)?,
            recent: block_rows(&db)?,
            today: paid_today(&db, now, self.dev_share)?,
        })
    }
}

/// The `limit` miners with the most shares of all time, with their totals as of `now`.
fn miner_totals(db: &Connection, now: u64, limit: usize) -> Result<Vec<MinerTotals>, Fault> {
    let today = (now / DAY) as i64;
    let week = today - 6;
    let mut st = db
            .prepare(
                "SELECT addr,
                    SUM(CASE WHEN day = ?1 THEN shares ELSE 0 END), SUM(CASE WHEN day >= ?2 THEN shares ELSE 0 END), SUM(shares),
                    SUM(CASE WHEN day = ?1 THEN blocks ELSE 0 END), SUM(CASE WHEN day >= ?2 THEN blocks ELSE 0 END), SUM(blocks),
                    SUM(CASE WHEN day = ?1 THEN active ELSE 0 END), SUM(CASE WHEN day >= ?2 THEN active ELSE 0 END), SUM(active),
                    MAX(last)
                 FROM miner_days GROUP BY addr ORDER BY SUM(shares) DESC, addr LIMIT ?3",
            )
            .map_err(f)?;
    let rows = st
        .query_map(params![today, week, limit as i64], |r| {
            let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                [n(1)?, n(2)?, n(3)?],
                [n(4)?, n(5)?, n(6)?],
                [n(7)?, n(8)?, n(9)?],
                n(10)?,
            ))
        })
        .map_err(f)?;
    let mut out = Vec::new();
    for r in rows {
        let (a, shares, blocks, active, last) = r.map_err(f)?;
        let addr =
            <[u8; 32]>::try_from(a.as_slice()).map_err(|_| Fault("the pool's file is damaged: an address".into()))?;
        out.push(MinerTotals {
            addr,
            shares,
            blocks,
            active,
            last,
        });
    }
    Ok(out)
}

/// The whole pool's shares and blocks for [day, week, all], whoever the miner (not only the listed ones).
fn pool_totals(db: &Connection, now: u64) -> Result<([u64; 3], [u64; 3]), Fault> {
    let today = (now / DAY) as i64;
    let week = today - 6;
    db
            .query_row(
                "SELECT COALESCE(SUM(CASE WHEN day = ?1 THEN shares END), 0), COALESCE(SUM(CASE WHEN day >= ?2 THEN shares END), 0),
                        COALESCE(SUM(shares), 0),
                        COALESCE(SUM(CASE WHEN day = ?1 THEN blocks END), 0), COALESCE(SUM(CASE WHEN day >= ?2 THEN blocks END), 0),
                        COALESCE(SUM(blocks), 0) FROM miner_days",
                params![today, week],
                |r| {
                    let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
                    Ok(([n(0)?, n(1)?, n(2)?], [n(3)?, n(4)?, n(5)?]))
                },
            )
            .map_err(f)
}

/// Miners with any share, all time.
fn miner_count(db: &Connection) -> Result<u64, Fault> {
    db.query_row("SELECT COUNT(DISTINCT addr) FROM miner_days", [], |r| {
        r.get::<_, i64>(0)
    })
    .map(|v| v as u64)
    .map_err(f)
}

/// The hours that have shares from `HOURS_READ` hours back to now, oldest first.
fn hour_rows(db: &Connection, now: u64) -> Result<Vec<HourRow>, Fault> {
    let from = (now / HOUR).saturating_sub(HOURS_READ) as i64;
    let mut st = db
        .prepare("SELECT hour, shares, work, blocks, expected FROM pool_hours WHERE hour >= ? ORDER BY hour")
        .map_err(f)?;
    let rows = st
        .query_map([from], |r| {
            let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
            Ok(HourRow {
                hour: n(0)?,
                shares: n(1)?,
                work: r.get(2)?,
                blocks: n(3)?,
                expected: r.get(4)?,
            })
        })
        .map_err(f)?;
    rows.map(|r| r.map_err(f)).collect()
}

/// The newest `BLOCKS_READ` blocks, newest first.
fn block_rows(db: &Connection) -> Result<Vec<BlockRow>, Fault> {
    let mut st = db
        .prepare("SELECT height, t, addr, effort, reward FROM pool_blocks ORDER BY seq DESC LIMIT ?")
        .map_err(f)?;
    let rows = st
        .query_map([BLOCKS_READ], |r| {
            let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
            Ok((n(0)?, n(1)?, r.get::<_, Vec<u8>>(2)?, r.get::<_, f64>(3)?, n(4)?))
        })
        .map_err(f)?;
    let mut out = Vec::new();
    for r in rows {
        let (height, t, a, effort, reward) = r.map_err(f)?;
        let addr =
            <[u8; 32]>::try_from(a.as_slice()).map_err(|_| Fault("the pool's file is damaged: an address".into()))?;
        out.push(BlockRow {
            height,
            t,
            addr,
            effort,
            reward,
        });
    }
    Ok(out)
}

/// (blocks, sum of rewards, sum of the miners' parts) of the blocks found since 00:00 UTC of `now`'s day.
fn paid_today(db: &Connection, now: u64, dev_share: bool) -> Result<(u64, u64, u64), Fault> {
    db.query_row(
        "SELECT COUNT(*), COALESCE(SUM(reward), 0), COALESCE(SUM((reward - (reward / 100) * ?) / 5), 0)
         FROM pool_blocks WHERE t >= ?",
        [dev_share as i64, (now / DAY * DAY) as i64],
        |r| {
            let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
            Ok((n(0)?, n(1)?, n(2)?))
        },
    )
    .map_err(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("goose-poolstore-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn open(d: &Path) -> PoolStore {
        PoolStore::open(d, b"test-chain", 512).unwrap()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    const A: Addr = [7; 32];
    const T: u64 = 1_800_000_000 / HOUR * HOUR; // the start of an hour

    fn block(height: u64) -> Option<BlockInfo> {
        Some(BlockInfo { height, reward: 1_000 })
    }

    #[test]
    fn a_file_of_another_chain_is_refused_and_left_as_it_was() {
        let d = dir("other-chain");
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join(DB_NAME);
        {
            // a pool file of another chain, in SQLite's plain journal mode (as any other program would leave it)
            let db = Connection::open(&path).unwrap();
            db.execute_batch(SQL).unwrap();
            db.execute("INSERT INTO meta(k, v) VALUES ('chain_id', ?)", [b"other-chain".to_vec()]).unwrap();
            db.execute("INSERT INTO meta(k, v) VALUES ('schema', ?)", [SCHEMA.to_string().into_bytes()]).unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        let e = PoolStore::open(&d, b"test-chain", 512).err().expect("refused");
        assert!(e.0.contains("another chain"), "{}", e.0);
        assert_eq!(std::fs::read(&path).unwrap(), before, "the other chain's file was changed");
        assert!(!d.join(format!("{DB_NAME}-wal")).exists());
        let db = Connection::open(&path).unwrap();
        let mode: String = db.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "delete");
        // its own chain's file still opens, in WAL
        drop(db);
        let d2 = dir("own-chain");
        let s = open(&d2);
        let mode: String = s.db.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "wal");
        drop(s);
        assert!(PoolStore::open(&d2, b"test-chain", 512).is_ok());
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&d2);
    }

    #[test]
    fn the_last_vault_note_survives_a_reopen_and_the_newest_replaces_it() {
        let d = dir("vault-last");
        let s = open(&d);
        assert_eq!(s.get_vault_last().unwrap(), None);
        let a = VaultNote {
            height: 240,
            time: 1_800_000_500,
            set_aside: 12_345,
        };
        s.put_vault_last(&a).unwrap();
        drop(s);
        let s = open(&d);
        assert_eq!(s.get_vault_last().unwrap(), Some(a));
        let b = VaultNote {
            height: 360,
            time: 1_800_001_000,
            set_aside: 0,
        };
        s.put_vault_last(&b).unwrap();
        s.put("vault_last", b"junk").unwrap();
        assert_eq!(
            s.get_vault_last().unwrap(),
            None,
            "text that does not parse reads as none"
        );
        s.put_vault_last(&b).unwrap();
        assert_eq!(s.get_vault_last().unwrap(), Some(b));
    }

    #[test]
    fn hours_add_up_inside_an_hour_and_split_across_two() {
        let d = dir("hours");
        let mut s = open(&d);
        s.add_share(&A, T, None, 0, 100.0, 0.25).unwrap();
        s.add_share(&A, T + 3_599, None, 5, 50.0, 0.125).unwrap();
        s.add_share(&A, T + 3_600, block(9), 5, 10.0, 0.5).unwrap();
        let r = s.reader().read(T + 3_700, 10).unwrap();
        assert_eq!(r.hours.len(), 2);
        let (h0, h1) = (&r.hours[0], &r.hours[1]);
        assert_eq!((h0.hour, h0.shares, h0.blocks), (T / HOUR, 2, 0));
        assert!(near(h0.work, 150.0) && near(h0.expected, 0.375));
        assert_eq!((h1.hour, h1.shares, h1.blocks), (T / HOUR + 1, 1, 1));
        assert!(near(h1.work, 10.0) && near(h1.expected, 0.5));
        // the hours before the last 24 are not read
        let r = s.reader().read(T + 30 * HOUR, 10).unwrap();
        assert!(r.hours.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_block_gets_the_effort_of_its_round_and_the_next_round_starts_at_zero() {
        let d = dir("effort");
        let mut s = open(&d);
        s.add_share(&A, T, None, 0, 1.0, 0.25).unwrap();
        s.add_share(&A, T + 1, None, 0, 1.0, 0.25).unwrap();
        assert!(near(s.round_exp(), 0.5));
        s.add_share(&A, T + 2, block(5), 0, 1.0, 0.25).unwrap();
        assert!(near(s.round_exp(), 0.0));
        s.add_share(&A, T + 3, None, 0, 1.0, 0.5).unwrap();
        s.add_share(&A, T + 4, block(6), 0, 1.0, 0.25).unwrap();
        let r = s.reader().read(T + 10, 10).unwrap();
        assert_eq!(r.recent.len(), 2);
        assert_eq!((r.recent[0].height, r.recent[1].height), (6, 5), "newest first");
        assert!(near(r.recent[1].effort, 0.75), "{}", r.recent[1].effort);
        assert!(near(r.recent[0].effort, 0.75), "{}", r.recent[0].effort);
        assert_eq!((r.recent[0].t, r.recent[0].addr, r.recent[0].reward), (T + 4, A, 1_000));
        // today's blocks: two, 1000 each, the miners' part (1000 - 10) / 5 = 198 each
        assert_eq!(r.today, (2, 2_000, 396));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn without_the_dev_share_the_miners_part_of_today_is_a_fifth_of_the_reward() {
        let d = dir("no-dev-share");
        let mut s = open(&d);
        s.add_share(&A, T, block(5), 0, 1.0, 0.25).unwrap();
        s.add_share(&A, T + 1, block(6), 0, 1.0, 0.25).unwrap();
        // two blocks of 1000: (1000 - 10) / 5 = 198 each with the dev share, 1000 / 5 = 200 each without
        assert_eq!(s.reader().read(T + 10, 10).unwrap().today, (2, 2_000, 396));
        assert_eq!(s.reader().with_dev_share(true).read(T + 10, 10).unwrap().today, (2, 2_000, 396));
        assert_eq!(s.reader().with_dev_share(false).read(T + 10, 10).unwrap().today, (2, 2_000, 400));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_round_survives_a_reopen() {
        let d = dir("reopen");
        {
            let mut s = open(&d);
            s.add_share(&A, T, None, 0, 1.0, 0.125).unwrap();
            s.add_share(&A, T + 1, None, 0, 1.0, 0.125).unwrap();
        }
        let mut s = open(&d);
        assert!(near(s.round_exp(), 0.25));
        s.add_share(&A, T + 2, block(3), 0, 1.0, 0.25).unwrap();
        let r = s.reader().read(T + 3, 10).unwrap();
        assert!(near(r.recent[0].effort, 0.5));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_made_before_the_history_opens_and_gains_its_tables() {
        let d = dir("old");
        {
            let mut s = open(&d);
            s.add_share(&A, T, block(1), 0, 1.0, 0.5).unwrap();
            s.db.execute_batch(
                "DROP TABLE pool_hours; DROP TABLE pool_blocks; DELETE FROM meta WHERE k = 'round_exp';",
            )
            .unwrap();
        }
        let mut s = open(&d);
        assert!(near(s.round_exp(), 0.0));
        let r = s.reader().read(T, 10).unwrap();
        assert!((r.hours.len(), r.recent.len(), r.today) == (0, 0, (0, 0, 0)));
        assert_eq!(r.shares, [1, 1, 1], "what was there is kept");
        s.add_share(&A, T + 1, block(2), 0, 2.0, 0.5).unwrap();
        let r = s.reader().read(T + 1, 10).unwrap();
        assert_eq!((r.hours.len(), r.recent.len()), (1, 1));
        assert_eq!(s.load().unwrap().1, 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn old_hours_and_blocks_beyond_the_newest_200_are_pruned() {
        let d = dir("prune");
        let mut s = open(&d);
        s.add_share(&A, T, None, 0, 1.0, 0.1).unwrap();
        // eight days later the first hour is out (eight days back stays)
        s.add_share(&A, T + 8 * DAY, None, 0, 1.0, 0.1).unwrap();
        let n = |s: &PoolStore| -> i64 {
            s.db.query_row("SELECT COUNT(*) FROM pool_hours", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(n(&s), 2);
        s.add_share(&A, T + 8 * DAY + HOUR, None, 0, 1.0, 0.1).unwrap();
        assert_eq!(n(&s), 2, "the hour 8 days and an hour back is gone");
        for k in 0..205u64 {
            s.add_share(&A, T + 9 * DAY + k, block(k), 0, 1.0, 0.1).unwrap();
        }
        let (count, low): (i64, i64) =
            s.db.query_row("SELECT COUNT(*), MIN(height) FROM pool_blocks", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((count, low), (200, 5));
        let r = s.reader().read(T + 9 * DAY + 300, 10).unwrap();
        assert_eq!((r.recent.len(), r.recent[0].height), (10, 204));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_unrelated_non_meta_sqlite_db_without_mutating_it() {
        let d = dir("unrelated");
        std::fs::create_dir_all(&d).unwrap();
        let db_path = d.join(DB_NAME);
        {
            let c = Connection::open(&db_path).unwrap();
            c.execute_batch("CREATE TABLE unrelated (k TEXT); INSERT INTO unrelated VALUES ('keep');")
                .unwrap();
        }
        let err = PoolStore::open(&d, &[0xab; 32], 100).err().expect("must refuse unrelated DB");
        assert!(err.0.contains("another chain or another schema"), "{}", err.0);
        let c = Connection::open(&db_path).unwrap();
        let jm: String = c.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_ne!(jm.to_ascii_lowercase(), "wal", "must not switch unrelated DB to WAL");
        let has_shares: bool = c
            .query_row("SELECT 1 FROM sqlite_master WHERE name='shares'", [], |_| Ok(true))
            .unwrap_or(false);
        assert!(!has_shares, "must not inject pool tables into unrelated DB");
        drop(c);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_view_only_foreign_wal_and_meta_without_shares_without_mutation() {
        // 1. View-only foreign SQLite DB (no tables at all) must be refused untouched
        let d1 = dir("view-only");
        std::fs::create_dir_all(&d1).unwrap();
        let p1 = d1.join(DB_NAME);
        {
            let c = Connection::open(&p1).unwrap();
            c.execute_batch("CREATE VIEW v AS SELECT 1;").unwrap();
        }
        assert!(PoolStore::open(&d1, &[0xab; 32], 100).is_err());
        {
            let c = Connection::open(&p1).unwrap();
            let jm: String = c.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
            assert_ne!(jm.to_ascii_lowercase(), "wal");
            let has_meta: bool = c
                .query_row("SELECT 1 FROM sqlite_master WHERE name='meta'", [], |_| Ok(true))
                .unwrap_or(false);
            assert!(!has_meta);
        }
        let _ = std::fs::remove_dir_all(&d1);

        // 2. Cleanly closed foreign WAL DB AND retained -wal / no -shm foreign WAL DB must be refused
        //    without creating a -shm sidecar in data_dir.
        let d2 = dir("foreign-wal");
        std::fs::create_dir_all(&d2).unwrap();
        let p2 = d2.join(DB_NAME);
        {
            let c = Connection::open(&p2).unwrap();
            c.pragma_update(None, "journal_mode", "WAL").unwrap();
            c.execute_batch("CREATE TABLE foreign_t (k TEXT);").unwrap();
        }
        let shm2 = PathBuf::from(format!("{}-shm", p2.display()));
        assert!(!shm2.exists());
        assert!(PoolStore::open(&d2, &[0xab; 32], 100).is_err());
        assert!(!shm2.exists(), "read-only immutable preflight must not create -shm sidecar");
        let _ = std::fs::remove_dir_all(&d2);

        let d2b = dir("foreign-wal-retained");
        std::fs::create_dir_all(&d2b).unwrap();
        let p2b = d2b.join(DB_NAME);
        let wal2b = PathBuf::from(format!("{}-wal", p2b.display()));
        let shm2b = PathBuf::from(format!("{}-shm", p2b.display()));
        {
            // Keep an open writer while snapshotting db + -wal to simulate a retained-WAL/no-shm crash state!
            let c = Connection::open(&p2b).unwrap();
            c.pragma_update(None, "journal_mode", "WAL").unwrap();
            c.pragma_update(None, "wal_autocheckpoint", 0i64).unwrap();
            c.execute_batch("CREATE TABLE foreign_wal_only (k TEXT); INSERT INTO foreign_wal_only VALUES ('x');")
                .unwrap();
            assert!(wal2b.exists() && std::fs::metadata(&wal2b).unwrap().len() > 0);
            let snap_db = std::fs::read(&p2b).unwrap();
            let snap_wal = std::fs::read(&wal2b).unwrap();
            drop(c);
            std::fs::write(&p2b, snap_db).unwrap();
            std::fs::write(&wal2b, snap_wal).unwrap();
            let _ = std::fs::remove_file(&shm2b);
        }
        assert!(wal2b.exists() && !shm2b.exists());
        assert!(PoolStore::open(&d2b, &[0xab; 32], 100).is_err());
        assert!(!shm2b.exists(), "retained-WAL foreign DB preflight must not create -shm in data_dir");
        let _ = std::fs::remove_dir_all(&d2b);

        // 3. Damaged pool DB with valid meta rows but missing shares table must be refused before migrations
        let d3 = dir("meta-no-shares");
        std::fs::create_dir_all(&d3).unwrap();
        let p3 = d3.join(DB_NAME);
        {
            let c = Connection::open(&p3).unwrap();
            c.execute_batch("CREATE TABLE meta (k TEXT PRIMARY KEY, v BLOB NOT NULL);").unwrap();
            c.execute("INSERT INTO meta(k,v) VALUES ('schema', ?)", [SCHEMA.to_string().as_bytes()]).unwrap();
            c.execute("INSERT INTO meta(k,v) VALUES ('chain_id', ?)", [&[0xab; 32][..]]).unwrap();
        }
        assert!(PoolStore::open(&d3, &[0xab; 32], 100).is_err());
        {
            let c = Connection::open(&p3).unwrap();
            let has_days: bool = c
                .query_row("SELECT 1 FROM sqlite_master WHERE name='days'", [], |_| Ok(true))
                .unwrap_or(false);
            assert!(!has_days, "must not run migrations when shares table is missing");
        }
        let _ = std::fs::remove_dir_all(&d3);

        // 4. On Unix, a backslash in a path is a literal filename character and must never alias to `/`.
        #[cfg(unix)]
        {
            let d4 = dir("bs\\foreign");
            std::fs::create_dir_all(&d4).unwrap();
            let p4 = d4.join(DB_NAME);
            {
                let c = Connection::open(&p4).unwrap();
                c.execute_batch("CREATE TABLE unrelated_bs (k TEXT);").unwrap();
            }
            assert!(PoolStore::open(&d4, &[0xab; 32], 100).is_err());
            let _ = std::fs::remove_dir_all(&d4);
        }

        // 5. Table named `sqliteXforeign` (testing that `_` is not treated as a SQL LIKE wildcard).
        let d5 = dir("sqlite-wildcard");
        std::fs::create_dir_all(&d5).unwrap();
        let p5 = d5.join(DB_NAME);
        {
            let c = Connection::open(&p5).unwrap();
            c.execute_batch("CREATE TABLE sqliteXforeign (k TEXT);").unwrap();
        }
        assert!(PoolStore::open(&d5, &[0xab; 32], 100).is_err());
        let _ = std::fs::remove_dir_all(&d5);
    }
}
