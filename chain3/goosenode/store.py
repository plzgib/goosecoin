"""What is on disk: one sqlite3 file in WAL mode (brief S-1, S-2). This file knows tables and
transactions and nothing about rules. Every write of the node goes through `Store.tx()`; an
exception inside it rolls the whole thing back, so a fault leaves the store as it was."""
import contextlib
import os
import sqlite3

from goose3.errors import NodeFault

SCHEMA_VERSION = 2                  # 2: the leaf and the state file lost claim_key (fresh balances, 2026-12-02)
# header status
HEADER, VALID, INVALID = 1, 2, 3
DB_NAME = "goosenode.sqlite3"
MAX_INT = (1 << 63) - 1          # sqlite integers are signed 64 bit; a clock above this is stored as this

_SCHEMA = """
CREATE TABLE meta (k TEXT PRIMARY KEY, v BLOB NOT NULL);
CREATE TABLE headers (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,      -- the order in which headers were first seen
    id BLOB NOT NULL UNIQUE,
    height INTEGER NOT NULL,
    parent BLOB NOT NULL,
    raw BLOB NOT NULL,                          -- the 194 header bytes
    work BLOB NOT NULL,                         -- chain work up to and including it, big-endian, unbounded (04 §4)
    status INTEGER NOT NULL,
    code TEXT,                                  -- the reason code of an invalid block
    seen INTEGER NOT NULL                       -- the node's clock when it was first stored
);
CREATE INDEX headers_parent ON headers(parent);
CREATE INDEX headers_height ON headers(height);
CREATE INDEX headers_status ON headers(status);
CREATE TABLE bodies (id BLOB PRIMARY KEY, body BLOB NOT NULL);
CREATE TABLE best (height INTEGER PRIMARY KEY, id BLOB NOT NULL);
CREATE TABLE statefiles (id BLOB PRIMARY KEY, height INTEGER NOT NULL, name TEXT NOT NULL);
"""


class StoreMismatch(NodeFault):
    """The database belongs to another schema, chain or parameter set. Nothing was changed."""


def work_to_bytes(w):
    return w.to_bytes((w.bit_length() + 7) // 8, "big")


def work_from_bytes(b):
    return int.from_bytes(b, "big")


class Store:
    def __init__(self, data_dir, chain_id, params_hash):
        self.dir = data_dir
        try:
            os.makedirs(data_dir, exist_ok=True)
            self.path = os.path.join(data_dir, DB_NAME)
            fresh = not os.path.exists(self.path)
            self.db = sqlite3.connect(self.path, isolation_level=None, check_same_thread=False)
            if not fresh:
                self._check_meta(chain_id, params_hash)         # reads only: a mismatch changes nothing
            self.db.execute("PRAGMA journal_mode=WAL")
            self.db.execute("PRAGMA synchronous=FULL")
            self.db.execute("PRAGMA foreign_keys=OFF")
            self._full = True
            if fresh or not self._has_tables():
                with self.tx():
                    for stmt in _SCHEMA.split(";"):
                        if stmt.strip():
                            self.db.execute(stmt)
                    self.db.executemany("INSERT INTO meta VALUES (?,?)", [
                        ("schema", str(SCHEMA_VERSION).encode()), ("chain_id", chain_id), ("params_hash", params_hash)])
        except sqlite3.Error as e:
            raise NodeFault(f"the store cannot be opened: {e}") from None
        self._in_tx = False

    def _has_tables(self):
        return self.db.execute("SELECT 1 FROM sqlite_master WHERE name='meta'").fetchone() is not None

    def _check_meta(self, chain_id, params_hash):
        if not self._has_tables():
            return
        got = dict(self.db.execute("SELECT k, v FROM meta").fetchall())
        if got.get("schema") != str(SCHEMA_VERSION).encode():
            self.db.close()
            raise StoreMismatch("the store has another schema version")
        if got.get("chain_id") != chain_id:
            self.db.close()
            raise StoreMismatch("the store belongs to another CHAIN_ID")
        if got.get("params_hash") != params_hash:
            self.db.close()
            raise StoreMismatch("the store belongs to another PARAMS_HASH")

    def close(self):
        try:
            self.db.close()
        except sqlite3.Error:
            pass

    # ------------------------------------------------------------ transactions
    @contextlib.contextmanager
    def tx(self, full=True):
        """One transaction. `full` asks for an fsync at commit (a block); header and body stores use
        full=False (a lost one is learned again)."""
        if getattr(self, "_in_tx", False):
            raise NodeFault("nested transaction")
        try:
            want = "FULL" if full else "NORMAL"
            if full != self._full:
                self.db.execute(f"PRAGMA synchronous={want}")
                self._full = full
            self.db.execute("BEGIN IMMEDIATE")
        except sqlite3.Error as e:
            raise NodeFault(f"the store cannot begin: {e}") from None
        self._in_tx = True
        try:
            yield self.db
            self.db.execute("COMMIT")
        except BaseException as e:
            try:
                self.db.execute("ROLLBACK")
            except sqlite3.Error:
                pass
            if isinstance(e, sqlite3.Error):
                raise NodeFault(f"the store failed: {e}") from None
            raise
        finally:
            self._in_tx = False

    def q(self, sql, args=()):
        try:
            return self.db.execute(sql, args)
        except sqlite3.Error as e:
            raise NodeFault(f"the store failed: {e}") from None

    # ------------------------------------------------------------ headers
    _COLS = "id, height, parent, raw, work, status, code, seen, seq"

    def header(self, bid):
        return self.q(f"SELECT {self._COLS} FROM headers WHERE id=?", (bid,)).fetchone()

    def children(self, bid):
        return self.q(f"SELECT {self._COLS} FROM headers WHERE parent=? ORDER BY seq", (bid,)).fetchall()

    def ids_at_height(self, height):
        """The ids of every header held at `height` (04 §2: the ASERT anchor without a walk when it is the only one)."""
        return [bytes(r[0]) for r in self.q("SELECT id FROM headers WHERE height=?", (height,)).fetchall()]

    def child_count(self, bid):
        return self.q("SELECT COUNT(*) FROM headers WHERE parent=?", (bid,)).fetchone()[0]

    def insert_header(self, bid, height, parent, raw, work, status, seen, code=None):
        self.db.execute("INSERT INTO headers (id, height, parent, raw, work, status, code, seen) VALUES (?,?,?,?,?,?,?,?)",
                        (bid, height, parent, raw, work_to_bytes(work), status, code, min(seen, MAX_INT)))

    def set_status(self, bid, status, code=None):
        self.db.execute("UPDATE headers SET status=?, code=? WHERE id=?", (status, code, bid))

    def delete_header(self, bid):
        self.db.execute("DELETE FROM headers WHERE id=?", (bid,))
        self.db.execute("DELETE FROM bodies WHERE id=?", (bid,))

    def headers_with_status(self, status):
        return self.q(f"SELECT {self._COLS} FROM headers WHERE status=? ORDER BY seq", (status,)).fetchall()

    # ------------------------------------------------------------ bodies
    def body(self, bid):
        r = self.q("SELECT body FROM bodies WHERE id=?", (bid,)).fetchone()
        return None if r is None else bytes(r[0])

    def has_body(self, bid):
        return self.q("SELECT 1 FROM bodies WHERE id=?", (bid,)).fetchone() is not None

    def put_body(self, bid, body):
        self.db.execute("INSERT OR REPLACE INTO bodies VALUES (?,?)", (bid, body))

    def drop_body(self, bid):
        self.db.execute("DELETE FROM bodies WHERE id=?", (bid,))

    # ------------------------------------------------------------ the best chain
    def best_id(self, height):
        r = self.q("SELECT id FROM best WHERE height=?", (height,)).fetchone()
        return None if r is None else bytes(r[0])

    def best_tip(self):
        r = self.q("SELECT height, id FROM best ORDER BY height DESC LIMIT 1").fetchone()
        return None if r is None else (r[0], bytes(r[1]))

    def set_best(self, fork_height, ids):
        """The best chain above `fork_height` becomes `ids` (heights fork_height + 1 ...). One call, inside tx()."""
        self.db.execute("DELETE FROM best WHERE height>?", (fork_height,))
        self.db.executemany("INSERT INTO best VALUES (?,?)", [(fork_height + 1 + i, b) for i, b in enumerate(ids)])

    def best_range(self, lo, hi):
        """(height, id) for lo <= height <= hi, ascending."""
        return [(h, bytes(i)) for h, i in self.q("SELECT height, id FROM best WHERE height>=? AND height<=? ORDER BY height",
                                                  (lo, hi)).fetchall()]

    # ------------------------------------------------------------ state files
    def statefiles(self):
        return [(bytes(i), h, n) for i, h, n in self.q("SELECT id, height, name FROM statefiles ORDER BY height").fetchall()]

    def add_statefile(self, bid, height, name):
        self.db.execute("INSERT OR REPLACE INTO statefiles VALUES (?,?,?)", (bid, height, name))

    def drop_statefile(self, bid):
        self.db.execute("DELETE FROM statefiles WHERE id=?", (bid,))

    # ------------------------------------------------------------ files
    def state_path(self, name):
        return os.path.join(self.dir, name)

    def write_file_durably(self, name, data):
        """S-4: under a temporary name, synced, renamed, and the directory synced. Not yet listed."""
        final = os.path.join(self.dir, name)
        tmp = final + ".tmp"
        try:
            with open(tmp, "wb") as f:
                f.write(data)
                f.flush()
                os.fsync(f.fileno())
            os.replace(tmp, final)
            self._sync_dir()
        except OSError as e:
            raise NodeFault(f"a state file cannot be written: {e}") from None

    def _sync_dir(self):
        try:
            fd = os.open(self.dir, os.O_RDONLY)
        except OSError:
            return
        try:
            os.fsync(fd)
        except OSError:
            pass
        finally:
            os.close(fd)

    def remove_file(self, name):
        try:
            os.remove(os.path.join(self.dir, name))
        except FileNotFoundError:
            pass
        except OSError as e:
            raise NodeFault(f"a state file cannot be removed: {e}") from None

    def sweep_unlisted_files(self):
        """S-4: a state file that is on disk but not listed is deleted (also leftover temporary files)."""
        listed = {n for _, _, n in self.statefiles()}
        for fn in os.listdir(self.dir):
            if fn.startswith("state-") and fn not in listed:
                self.remove_file(fn)

    # ------------------------------------------------------------ meta
    def meta(self, key, default=None):
        r = self.q("SELECT v FROM meta WHERE k=?", (key,)).fetchone()
        return default if r is None else bytes(r[0])

    def set_meta(self, key, value):
        self.db.execute("INSERT OR REPLACE INTO meta VALUES (?,?)", (key, value))

    def best_chain_desc(self, lo, hi):
        """(height, work, raw header) of the best chain for lo <= height <= hi, highest first."""
        return self.q("SELECT b.height, h.work, h.raw FROM best b JOIN headers h ON h.id=b.id "
                      "WHERE b.height>=? AND b.height<=? ORDER BY b.height DESC", (lo, hi)).fetchall()
