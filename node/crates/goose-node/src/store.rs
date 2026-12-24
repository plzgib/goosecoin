//! What is on disk: one SQLite file in WAL mode (chain3/goosenode/store.py). The tables are the
//! Python node's, so either node opens the other's data folder. This file knows tables and
//! transactions and nothing about rules. Every write goes through [`Store::tx`]; an error inside it
//! rolls the whole thing back, so a fault leaves the store as it was.

use std::cell::Cell;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use goose_rules::bigint::U512;
use rusqlite::{params, Connection, OptionalExtension};

use crate::net::guard::log;
use crate::Fault;

pub const SCHEMA_VERSION: u32 = 2;
pub const HEADER: i64 = 1;
pub const VALID: i64 = 2;
pub const INVALID: i64 = 3;
pub const DB_NAME: &str = "goosenode.sqlite3";
const MAX_INT: u64 = (1 << 63) - 1;

const SCHEMA: &str = "
CREATE TABLE meta (k TEXT PRIMARY KEY, v BLOB NOT NULL);
CREATE TABLE headers (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id BLOB NOT NULL UNIQUE,
    height INTEGER NOT NULL,
    parent BLOB NOT NULL,
    raw BLOB NOT NULL,
    work BLOB NOT NULL,
    status INTEGER NOT NULL,
    code TEXT,
    seen INTEGER NOT NULL
);
CREATE INDEX headers_parent ON headers(parent);
CREATE INDEX headers_height ON headers(height);
CREATE INDEX headers_status ON headers(status);
CREATE TABLE bodies (id BLOB PRIMARY KEY, body BLOB NOT NULL);
CREATE TABLE best (height INTEGER PRIMARY KEY, id BLOB NOT NULL);
CREATE TABLE statefiles (id BLOB PRIMARY KEY, height INTEGER NOT NULL, name TEXT NOT NULL);
";

/// Which block of the best chain holds each transaction (the lookup of `GET /api/tx`), and which blocks
/// hold a send from or to each address (`GET /api/history`). It is made
/// at every start if it is missing (a data folder from before it existed, or from the Python node),
/// so it is not part of `SCHEMA` and the other node ignores it.
const TXINDEX: &str = "
CREATE TABLE IF NOT EXISTS txindex (txid BLOB PRIMARY KEY, height INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS txindex_height ON txindex(height);
CREATE TABLE IF NOT EXISTS addrindex (addr BLOB, height INTEGER, PRIMARY KEY (addr, height)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS addrindex_height ON addrindex(height);
";
/// The meta key that says up to which block of the best chain `txindex` and `addrindex` are complete:
/// 8 bytes of height (big end first), then the block id. (A folder that only has the older `txindex_tip`
/// gets both made again, once, and loses that mark with the rows it stood for.)
const TXINDEX_TIP: &str = "index_tip";
/// The most heights one `GET /api/history` answers.
const HISTORY_MAX: i64 = 50;

pub type Id = [u8; 32];

/// One row of `headers`.
#[derive(Clone, Debug)]
pub struct Row {
    pub id: Id,
    pub height: u64,
    pub parent: Id,
    pub raw: Vec<u8>,
    pub work: U512,
    pub status: i64,
    pub code: Option<String>,
    pub seen: u64,
    pub seq: i64,
}

pub fn work_to_bytes(w: &U512) -> Vec<u8> {
    w.to_be_min()
}

pub fn work_from_bytes(b: &[u8]) -> U512 {
    U512::from_be_slice(b).unwrap_or_default()
}

fn id32(b: Vec<u8>) -> Id {
    let mut out = [0u8; 32];
    if b.len() == 32 {
        out.copy_from_slice(&b);
    }
    out
}

fn f(e: rusqlite::Error) -> Fault {
    Fault(format!("the store failed: {e}"))
}

pub struct Store {
    pub dir: PathBuf,
    db: Connection,
    full: Cell<bool>,
    in_tx: Cell<bool>,
}

const COLS: &str = "id, height, parent, raw, work, status, code, seen, seq";

fn row_of(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    let work: Vec<u8> = r.get(4)?;
    Ok(Row {
        id: id32(r.get(0)?),
        height: r.get::<_, i64>(1)? as u64,
        parent: id32(r.get(2)?),
        raw: r.get(3)?,
        work: work_from_bytes(&work),
        status: r.get(5)?,
        code: r.get(6)?,
        seen: r.get::<_, i64>(7)? as u64,
        seq: r.get(8)?,
    })
}

impl Store {
    /// Opens or makes the store. A store of another schema, chain or parameter set is refused and
    /// left unchanged (`mismatch` true).
    pub fn open(dir: &Path, chain_id: &[u8], params_hash: &[u8]) -> Result<Store, Fault> {
        fs::create_dir_all(dir).map_err(|e| Fault(format!("the store cannot be opened: {e}")))?;
        let path = dir.join(DB_NAME);
        let fresh = !path.exists();
        let db = Connection::open(&path).map_err(|e| Fault(format!("the store cannot be opened: {e}")))?;
        let s = Store {
            dir: dir.to_path_buf(),
            db,
            full: Cell::new(true),
            in_tx: Cell::new(false),
        };
        if !fresh && s.has_tables()? {
            s.check_meta(chain_id, params_hash)?;
        }
        s.db.pragma_update(None, "journal_mode", "WAL").map_err(f)?;
        s.db.pragma_update(None, "synchronous", "FULL").map_err(f)?;
        s.db.pragma_update(None, "foreign_keys", "OFF").map_err(f)?;
        let make = fresh || !s.has_tables()?;
        if make {
            s.tx(true, |st| {
                st.db.execute_batch(SCHEMA).map_err(f)?;
                for (k, v) in [
                    ("schema", SCHEMA_VERSION.to_string().into_bytes()),
                    ("chain_id", chain_id.to_vec()),
                    ("params_hash", params_hash.to_vec()),
                ] {
                    st.db
                        .execute("INSERT INTO meta VALUES (?1, ?2)", params![k, v])
                        .map_err(f)?;
                }
                Ok(())
            })?;
        }
        s.db.execute_batch(TXINDEX).map_err(f)?;
        Ok(s)
    }

    fn has_tables(&self) -> Result<bool, Fault> {
        Ok(self
            .db
            .query_row("SELECT 1 FROM sqlite_master WHERE name='meta'", [], |_| Ok(()))
            .optional()
            .map_err(f)?
            .is_some())
    }

    fn check_meta(&self, chain_id: &[u8], params_hash: &[u8]) -> Result<(), Fault> {
        let get = |k: &str| self.meta(k);
        if get("schema")? != Some(SCHEMA_VERSION.to_string().into_bytes()) {
            return Err(Fault("the store has another schema version".into()));
        }
        if get("chain_id")?.as_deref() != Some(chain_id) {
            return Err(Fault("the store belongs to another CHAIN_ID".into()));
        }
        if get("params_hash")?.as_deref() != Some(params_hash) {
            return Err(Fault("the store belongs to another PARAMS_HASH".into()));
        }
        Ok(())
    }

    // ------------------------------------------------------------ transactions

    /// One transaction. `full` asks for an fsync at commit (a block); header and body stores use
    /// full=false (a lost one is learned again).
    pub fn tx<T>(&self, full: bool, body: impl FnOnce(&Store) -> Result<T, Fault>) -> Result<T, Fault> {
        if self.in_tx.get() {
            return Err(Fault("nested transaction".into()));
        }
        if full != self.full.get() {
            self.db
                .pragma_update(None, "synchronous", if full { "FULL" } else { "NORMAL" })
                .map_err(f)?;
            self.full.set(full);
        }
        self.db
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|e| Fault(format!("the store cannot begin: {e}")))?;
        self.in_tx.set(true);
        let out = body(self);
        let out = match out {
            Ok(v) => self.db.execute_batch("COMMIT").map(|_| v).map_err(f),
            Err(e) => Err(e),
        };
        if out.is_err() {
            let _ = self.db.execute_batch("ROLLBACK");
        }
        self.in_tx.set(false);
        out
    }

    // ------------------------------------------------------------ headers

    pub fn header(&self, bid: &Id) -> Result<Option<Row>, Fault> {
        self.db
            .query_row(&format!("SELECT {COLS} FROM headers WHERE id=?1"), [&bid[..]], row_of)
            .optional()
            .map_err(f)
    }

    fn rows(&self, sql: &str, p: impl rusqlite::Params) -> Result<Vec<Row>, Fault> {
        let mut st = self.db.prepare_cached(sql).map_err(f)?;
        let it = st.query_map(p, row_of).map_err(f)?;
        it.collect::<Result<Vec<_>, _>>().map_err(f)
    }

    pub fn children(&self, bid: &Id) -> Result<Vec<Row>, Fault> {
        self.rows(
            &format!("SELECT {COLS} FROM headers WHERE parent=?1 ORDER BY seq"),
            [&bid[..]],
        )
    }

    /// The ids of every header held at `height` (04 §2: finds the ASERT anchor without a walk when it is the only one).
    pub fn ids_at_height(&self, height: u64) -> Result<Vec<Id>, Fault> {
        let mut st = self.db.prepare_cached("SELECT id FROM headers WHERE height=?1").map_err(f)?;
        let it = st.query_map([height as i64], |r| r.get::<_, Vec<u8>>(0)).map_err(f)?;
        Ok(it.collect::<Result<Vec<_>, _>>().map_err(f)?.into_iter().map(id32).collect())
    }

    pub fn child_ids(&self, bid: &Id) -> Result<Vec<Id>, Fault> {
        let mut st = self
            .db
            .prepare_cached("SELECT id FROM headers WHERE parent=?1 ORDER BY seq")
            .map_err(f)?;
        let it = st.query_map([&bid[..]], |r| r.get::<_, Vec<u8>>(0)).map_err(f)?;
        Ok(it
            .collect::<Result<Vec<_>, _>>()
            .map_err(f)?
            .into_iter()
            .map(id32)
            .collect())
    }

    pub fn insert_header(
        &self,
        bid: &Id,
        height: u64,
        parent: &Id,
        raw: &[u8],
        work: &U512,
        status: i64,
        seen: u64,
        code: Option<&str>,
    ) -> Result<(), Fault> {
        self.db
            .execute(
                "INSERT INTO headers (id, height, parent, raw, work, status, code, seen) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params![&bid[..], height as i64, &parent[..], raw, work_to_bytes(work), status, code, seen.min(MAX_INT) as i64],
            )
            .map(|_| ())
            .map_err(f)
    }

    pub fn set_status(&self, bid: &Id, status: i64, code: Option<&str>) -> Result<(), Fault> {
        self.db
            .execute(
                "UPDATE headers SET status=?1, code=?2 WHERE id=?3",
                params![status, code, &bid[..]],
            )
            .map(|_| ())
            .map_err(f)
    }

    pub fn delete_header(&self, bid: &Id) -> Result<(), Fault> {
        self.db
            .execute("DELETE FROM headers WHERE id=?1", [&bid[..]])
            .map_err(f)?;
        self.db
            .execute("DELETE FROM bodies WHERE id=?1", [&bid[..]])
            .map_err(f)?;
        Ok(())
    }

    pub fn headers_with_status(&self, status: i64) -> Result<Vec<Row>, Fault> {
        self.rows(
            &format!("SELECT {COLS} FROM headers WHERE status=?1 ORDER BY seq"),
            [status],
        )
    }

    pub fn ids_with_status_code(&self, status: i64, code: &str) -> Result<Vec<Id>, Fault> {
        let mut st = self
            .db
            .prepare("SELECT id FROM headers WHERE status=?1 AND code=?2")
            .map_err(f)?;
        let it = st
            .query_map(params![status, code], |r| r.get::<_, Vec<u8>>(0))
            .map_err(f)?;
        Ok(it
            .collect::<Result<Vec<_>, _>>()
            .map_err(f)?
            .into_iter()
            .map(id32)
            .collect())
    }

    /// At start: (id, parent, work, size) of every stored block that is not on the best chain and not invalid.
    pub fn side_rows(&self) -> Result<Vec<(Id, Id, U512, u64)>, Fault> {
        let mut st = self
            .db
            .prepare(
                "SELECT h.id, h.parent, h.work, LENGTH(h.raw) + COALESCE(LENGTH(b.body), 0) FROM headers h \
                 LEFT JOIN best ON best.id = h.id LEFT JOIN bodies b ON b.id = h.id \
                 WHERE best.id IS NULL AND h.status != ?1 ORDER BY h.seq",
            )
            .map_err(f)?;
        let it = st
            .query_map([INVALID], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(f)?;
        let mut out = Vec::new();
        for x in it {
            let (a, b, w, n) = x.map_err(f)?;
            out.push((id32(a), id32(b), work_from_bytes(&w), n as u64));
        }
        Ok(out)
    }

    // ------------------------------------------------------------ bodies

    pub fn body(&self, bid: &Id) -> Result<Option<Vec<u8>>, Fault> {
        self.db
            .query_row("SELECT body FROM bodies WHERE id=?1", [&bid[..]], |r| r.get(0))
            .optional()
            .map_err(f)
    }

    pub fn has_body(&self, bid: &Id) -> Result<bool, Fault> {
        Ok(self
            .db
            .query_row("SELECT 1 FROM bodies WHERE id=?1", [&bid[..]], |_| Ok(()))
            .optional()
            .map_err(f)?
            .is_some())
    }

    pub fn put_body(&self, bid: &Id, body: &[u8]) -> Result<(), Fault> {
        self.db
            .execute("INSERT OR REPLACE INTO bodies VALUES (?1, ?2)", params![&bid[..], body])
            .map(|_| ())
            .map_err(f)
    }

    pub fn drop_body(&self, bid: &Id) -> Result<(), Fault> {
        self.db
            .execute("DELETE FROM bodies WHERE id=?1", [&bid[..]])
            .map(|_| ())
            .map_err(f)
    }

    // ------------------------------------------------------------ the best chain

    pub fn best_id(&self, height: u64) -> Result<Option<Id>, Fault> {
        if height > MAX_INT {
            return Ok(None);
        }
        Ok(self
            .db
            .query_row("SELECT id FROM best WHERE height=?1", [height as i64], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .optional()
            .map_err(f)?
            .map(id32))
    }

    pub fn best_tip(&self) -> Result<Option<(u64, Id)>, Fault> {
        Ok(self
            .db
            .query_row("SELECT height, id FROM best ORDER BY height DESC LIMIT 1", [], |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get::<_, Vec<u8>>(1)?))
            })
            .optional()
            .map_err(f)?
            .map(|(h, i)| (h, id32(i))))
    }

    /// The best chain above `fork_height` becomes `ids` (heights fork_height + 1 ...). Inside tx().
    pub fn set_best(&self, fork_height: i64, ids: &[Id]) -> Result<(), Fault> {
        self.db
            .execute("DELETE FROM best WHERE height>?1", [fork_height])
            .map_err(f)?;
        // the blocks that leave the best chain take their transactions out of the lookup
        self.db
            .execute("DELETE FROM txindex WHERE height>?1", [fork_height])
            .map_err(f)?;
        self.db
            .execute("DELETE FROM addrindex WHERE height>?1", [fork_height])
            .map_err(f)?;
        let mut st = self.db.prepare_cached("INSERT INTO best VALUES (?1, ?2)").map_err(f)?;
        for (i, b) in ids.iter().enumerate() {
            st.execute(params![fork_height + 1 + i as i64, &b[..]]).map_err(f)?;
        }
        Ok(())
    }

    /// (height, id) for lo <= height <= hi, ascending.
    pub fn best_range(&self, lo: u64, hi: u64) -> Result<Vec<(u64, Id)>, Fault> {
        let (lo, hi) = (lo.min(MAX_INT) as i64, hi.min(MAX_INT) as i64);
        let mut st = self
            .db
            .prepare_cached("SELECT height, id FROM best WHERE height>=?1 AND height<=?2 ORDER BY height")
            .map_err(f)?;
        let it = st
            .query_map([lo, hi], |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, Vec<u8>>(1)?)))
            .map_err(f)?;
        let mut out = Vec::new();
        for x in it {
            let (h, i) = x.map_err(f)?;
            out.push((h, id32(i)));
        }
        Ok(out)
    }

    /// (height, work, raw header) of the best chain for lo <= height <= hi, highest first.
    pub fn best_chain_desc(&self, lo: u64, hi: u64) -> Result<Vec<(u64, U512, Vec<u8>)>, Fault> {
        let (lo, hi) = (lo.min(MAX_INT) as i64, hi.min(MAX_INT) as i64);
        let mut st = self
            .db
            .prepare_cached(
                "SELECT b.height, h.work, h.raw FROM best b JOIN headers h ON h.id=b.id \
                 WHERE b.height>=?1 AND b.height<=?2 ORDER BY b.height DESC",
            )
            .map_err(f)?;
        let it = st
            .query_map([lo, hi], |r| {
                Ok((
                    r.get::<_, i64>(0)? as u64,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(f)?;
        let mut out = Vec::new();
        for x in it {
            let (h, w, raw) = x.map_err(f)?;
            out.push((h, work_from_bytes(&w), raw));
        }
        Ok(out)
    }

    // ------------------------------------------------------------ the transaction lookup

    /// The height of the best-chain block that holds this transaction.
    pub fn txindex_height(&self, txid: &Id) -> Result<Option<u64>, Fault> {
        Ok(self
            .db
            .query_row("SELECT height FROM txindex WHERE txid=?1", [&txid[..]], |r| {
                r.get::<_, i64>(0)
            })
            .optional()
            .map_err(f)?
            .map(|h| h as u64))
    }

    /// The heights below `before` of the best-chain blocks that hold a send from or to `addr`, highest first.
    pub fn history(&self, addr: &Id, before: u64) -> Result<Vec<u64>, Fault> {
        let mut st = self
            .db
            .prepare_cached("SELECT height FROM addrindex WHERE addr=?1 AND height<?2 ORDER BY height DESC LIMIT ?3")
            .map_err(f)?;
        let it = st
            .query_map(params![&addr[..], before.min(MAX_INT) as i64, HISTORY_MAX], |r| r.get::<_, i64>(0))
            .map_err(f)?;
        it.map(|h| h.map(|h| h as u64).map_err(f)).collect()
    }

    /// The transactions of the best-chain block at `height`, and the addresses its sends name. Inside tx().
    pub fn txindex_add(&self, height: u64, (txids, addrs): &(Vec<Id>, Vec<Id>)) -> Result<(), Fault> {
        let height = height.min(MAX_INT) as i64;
        let mut st = self
            .db
            .prepare_cached("INSERT OR REPLACE INTO txindex VALUES (?1, ?2)")
            .map_err(f)?;
        for t in txids {
            st.execute(params![&t[..], height]).map_err(f)?;
        }
        let mut st = self
            .db
            .prepare_cached("INSERT OR IGNORE INTO addrindex VALUES (?1, ?2)")
            .map_err(f)?;
        for a in addrs {
            st.execute(params![&a[..], height]).map_err(f)?;
        }
        Ok(())
    }

    /// Says that the lookup is complete up to this block of the best chain. Inside tx().
    pub fn txindex_mark(&self, height: u64, bid: &Id) -> Result<(), Fault> {
        let mut v = height.to_be_bytes().to_vec();
        v.extend_from_slice(bid);
        self.set_meta(TXINDEX_TIP, &v)
    }

    /// The block the lookup was last complete up to, if it ever was.
    pub fn txindex_marked(&self) -> Result<Option<(u64, Id)>, Fault> {
        Ok(self.meta(TXINDEX_TIP)?.filter(|v| v.len() == 40).map(|v| {
            let h = u64::from_be_bytes(v[..8].try_into().unwrap());
            (h, id32(v[8..].to_vec()))
        }))
    }

    /// Forgets everything the lookup holds above `height` (all of it for `None`). Inside tx().
    pub fn txindex_forget(&self, height: Option<u64>) -> Result<(), Fault> {
        let above = height.map_or(-1, |h| h.min(MAX_INT) as i64);
        for t in ["txindex", "addrindex"] {
            self.db
                .execute(&format!("DELETE FROM {t} WHERE height>?1"), [above])
                .map_err(f)?;
        }
        self.db
            .execute("DELETE FROM meta WHERE k IN (?1, 'txindex_tip')", [TXINDEX_TIP])
            .map_err(f)?;
        Ok(())
    }

    // ------------------------------------------------------------ state files

    pub fn statefiles(&self) -> Result<Vec<(Id, u64, String)>, Fault> {
        let mut st = self
            .db
            .prepare("SELECT id, height, name FROM statefiles ORDER BY height")
            .map_err(f)?;
        let it = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(f)?;
        let mut out = Vec::new();
        for x in it {
            let (i, h, n) = x.map_err(f)?;
            out.push((id32(i), h, n));
        }
        Ok(out)
    }

    pub fn add_statefile(&self, bid: &Id, height: u64, name: &str) -> Result<(), Fault> {
        self.db
            .execute(
                "INSERT OR REPLACE INTO statefiles VALUES (?1, ?2, ?3)",
                params![&bid[..], height as i64, name],
            )
            .map(|_| ())
            .map_err(f)
    }

    pub fn drop_statefile(&self, bid: &Id) -> Result<(), Fault> {
        self.db
            .execute("DELETE FROM statefiles WHERE id=?1", [&bid[..]])
            .map(|_| ())
            .map_err(f)
    }

    // ------------------------------------------------------------ files

    pub fn state_path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// S-4: under a temporary name, synced, renamed, and the directory synced. Not yet listed.
    pub fn write_file_durably(&self, name: &str, data: &[u8]) -> Result<(), Fault> {
        let fin = self.dir.join(name);
        let tmp = self.dir.join(format!("{name}.tmp"));
        let w = || -> std::io::Result<()> {
            let mut fh = fs::File::create(&tmp)?;
            fh.write_all(data)?;
            fh.sync_all()?;
            fs::rename(&tmp, &fin)?;
            if let Ok(d) = fs::File::open(&self.dir) {
                let _ = d.sync_all();
            }
            Ok(())
        };
        w().map_err(|e| Fault(format!("a state file cannot be written: {e}")))
    }

    /// Removes a file that is no longer listed. One that cannot be removed now stays for the sweep of a later
    /// start, and the log says why.
    pub fn remove_file(&self, name: &str) {
        match fs::remove_file(self.dir.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                log::warn(&format!("the old file {} cannot be removed yet: {e}", log::esc(name, 100)))
            }
            _ => {}
        }
    }

    /// S-4: a state file that is on disk but not listed is deleted (also leftover temporary files).
    pub fn sweep_unlisted_files(&self) -> Result<(), Fault> {
        let listed: std::collections::HashSet<String> = self.statefiles()?.into_iter().map(|x| x.2).collect();
        if let Ok(rd) = fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with("state-") && !listed.contains(&n) {
                    self.remove_file(&n);
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ meta

    pub fn meta(&self, key: &str) -> Result<Option<Vec<u8>>, Fault> {
        self.db
            .query_row("SELECT v FROM meta WHERE k=?1", [key], |r| r.get(0))
            .optional()
            .map_err(f)
    }

    pub fn set_meta(&self, key: &str, value: &[u8]) -> Result<(), Fault> {
        self.db
            .execute("INSERT OR REPLACE INTO meta VALUES (?1, ?2)", params![key, value])
            .map(|_| ())
            .map_err(f)
    }

    /// For tests and tools: a raw query that returns one integer.
    pub fn count(&self, sql: &str) -> Result<i64, Fault> {
        self.db.query_row(sql, [], |r| r.get(0)).map_err(f)
    }
}

impl Store {
    /// Moves the WAL into the main file (so that the folder can be copied as it stands).
    pub fn checkpoint(&self) -> Result<(), Fault> {
        self.db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .map_err(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_leftover_file_that_cannot_be_removed_does_not_stop_the_start() {
        let d = std::env::temp_dir().join(format!("goose-store-leftover-{}", std::process::id()));
        let s = Store::open(&d, b"test-chain", b"params").unwrap();
        fs::create_dir(d.join("state-held")).unwrap(); // a directory: removing it as a file fails
        fs::write(d.join("state-old"), b"x").unwrap();
        s.sweep_unlisted_files().unwrap();
        s.remove_file("state-gone"); // no such file: nothing to say
        assert!(d.join("state-held").exists() && !d.join("state-old").exists());
        let said = |n: &str| log::lines().iter().any(|l| l.contains(&format!("the old file {n} cannot be removed yet")));
        assert!(said("state-held") && !said("state-gone"));
        let _ = fs::remove_dir_all(&d);
    }
}
