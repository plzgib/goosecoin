"""Regression tests for deploy conf.json secret isolation, store durability/load resilience,
and keep-record preservation when chain tips regress."""
import json
import os
import stat
import tempfile
import threading
from types import SimpleNamespace

from fetchers.deploy import start as deploy_start
from fetchers.a import store as a_store
from fetchers.b import store as b_store
from fetchers.c import store as c_store


def test_write_secret_conf_replaces_preexisting_world_readable_or_symlink_target():
    with tempfile.TemporaryDirectory() as td:
        data_dir = os.path.join(td, "a")
        os.makedirs(data_dir, mode=0o777)
        os.chmod(data_dir, 0o777)
        victim = os.path.join(td, "victim.txt")
        with open(victim, "w") as f:
            f.write("original")
        conf_path = os.path.join(data_dir, "conf.json")
        os.symlink(victim, conf_path)

        out = deploy_start.write_secret_conf(data_dir, {"secret_hex": "aa" * 32})
        assert out == conf_path
        # Symlink target must never be written through.
        assert open(victim).read() == "original"
        # Resulting conf.json must be a regular 0600 file inside a 0700 dir.
        st_dir = os.lstat(data_dir)
        assert stat.S_IMODE(st_dir.st_mode) == 0o700
        st_file = os.lstat(conf_path)
        assert stat.S_ISREG(st_file.st_mode)
        assert stat.S_IMODE(st_file.st_mode) == 0o600
        assert json.load(open(conf_path))["secret_hex"] == "aa" * 32

        # A symlinked data_dir itself must be refused outright.
        sym_dir = os.path.join(td, "sym")
        os.symlink(data_dir, sym_dir)
        raised = False
        try:
            deploy_start.write_secret_conf(sym_dir, {"secret_hex": "bb" * 32})
        except RuntimeError:
            raised = True
        assert raised, "symlinked data_dir must be rejected"


def test_stores_tolerate_malformed_persisted_entries_and_keep_dirty_on_save_failure():
    with tempfile.TemporaryDirectory() as td:
        # Fetcher A store: bad hex on load must not crash; failed save must keep dirty=True.
        pa = os.path.join(td, "a_recs.json")
        with open(pa, "w") as f:
            json.dump({"requests": ["not-hex"], "keeps": [123], "aside_requests": "bad"}, f)
        sa = a_store.Store(SimpleNamespace(), path=pa)
        assert sa.counts() == (0, 0, 0)
        sa.dirty = True
        sa.path = os.path.join(td, "missing-dir", "recs.json")
        try:
            sa.save()
        except OSError:
            pass
        assert sa.dirty is True, "A store must keep dirty=True after save failure"

        # Fetcher B store: bad hex in passed must not crash; failed save must keep dirty=True.
        pb = os.path.join(td, "b_recs.json")
        with open(pb, "w") as f:
            json.dump({"requests": ["zz"], "passed": ["not-hex", "00" * 32]}, f)
        fake_o = SimpleNamespace(knobs={"per_sender_queue": 10}, lk=threading.RLock())
        sb = b_store.Store(fake_o, pb)
        sb.load()
        assert bytes.fromhex("00" * 32) in sb.passed
        sb.dirty = True
        sb.path = os.path.join(td, "missing-dir", "b_recs.json")
        try:
            sb.save(force=True)
        except OSError:
            pass
        assert sb.dirty is True, "B store must keep dirty=True after save failure"

        # Fetcher C store: missing state key on load must not crash, and max_tip round-trips atomically in records.json.
        pc = os.path.join(td, "c_recs.json")
        with open(pc, "w") as f:
            json.dump([{"type": "keep", "hex": "zz"}, {"type": "keep", "hex": "00"}, "bad"], f)
        fake_fx = SimpleNamespace(conf={"data_dir": td})
        sc = c_store.Store(fake_fx)
        sc.path = pc
        sc.load()
        assert sc.counts() == {"requests": 0, "keeps": 0}
        sc.note_tip(42)
        sc.save()
        sc2 = c_store.Store(fake_fx)
        sc2.path = pc
        sc2.load()
        assert sc2.max_tip == 42, "C store must persist and reload max_tip atomically in records.json"

        # Directory fsync must propagate genuine I/O failures (EIO) while tolerating EINVAL.
        import errno
        orig_fsync = os.fsync
        try:
            os.fsync = lambda _fd: (_ for _ in ()).throw(OSError(errno.EINVAL, "not supported"))
            a_store._sync_dir(pa)
            os.fsync = lambda _fd: (_ for _ in ()).throw(OSError(errno.EIO, "io error"))
            raised_eio = False
            try:
                a_store._sync_dir(pa)
            except OSError as e:
                raised_eio = (e.errno == errno.EIO)
            assert raised_eio, "_sync_dir must propagate genuine EIO failures"
        finally:
            os.fsync = orig_fsync


def test_keep_records_preserved_when_prune_keeps_is_false():
    fake_sci = SimpleNamespace(user=lambda uid: None, users={})
    fake_state = SimpleNamespace(sci=fake_sci)
    fake_pub = SimpleNamespace(tip=0, state=fake_state)

    # A
    ctx_a = SimpleNamespace(
        pub=lambda: fake_pub,
        newest_file=lambda: None,
        knobs={"request_life_blocks": 10},
        params=SimpleNamespace(SNAP_AGE_BLOCKS=10),
    )
    sa = a_store.Store(ctx_a, path=None)
    sa.keep[7] = SimpleNamespace(uid=7, obj=SimpleNamespace(addr=b"\x01" * 32), raw=b"k")
    sa.maintain(prune_keeps=False)
    assert 7 in sa.keep, "A must not wipe keeps when tip regressed"

    # B
    fake_o = SimpleNamespace(
        knobs={"per_sender_queue": 10, "request_life_blocks": 10},
        params=SimpleNamespace(SNAP_AGE_BLOCKS=10),
        lk=threading.RLock(),
        chain=SimpleNamespace(tip=0, tip_state=lambda: fake_state),
        newest_users=lambda: None,
    )
    sb = b_store.Store(fake_o, None)
    sb.keep[7] = SimpleNamespace(obj=SimpleNamespace(addr=b"\x01" * 32), raw=b"k")
    sb.sweep(prune_keeps=False)
    assert 7 in sb.keep, "B must not wipe keeps when tip regressed"

    # C
    with tempfile.TemporaryDirectory() as td:
        fake_fx = SimpleNamespace(
            conf={"data_dir": td},
            chain=SimpleNamespace(tip=0, state=lambda: fake_state),
            newest=None,
            knobs={"request_life_blocks": 10},
            params=SimpleNamespace(SNAP_AGE_BLOCKS=10),
        )
        sc = c_store.Store(fake_fx)
        sc.held["keep"][7] = SimpleNamespace(addr=b"\x01" * 32, raw=b"k")
        sc.sweep(prune_keeps=False)
        assert 7 in sc.held["keep"], "C must not wipe keeps when tip regressed"


def test_same_height_chain_switch_defers_keep_pruning_and_a_snapshot_error_keeps_dirty():
    with tempfile.TemporaryDirectory() as td:
        # Same-height chain switch (tip 100, id A -> tip 100, id B) must defer keep pruning across A/B/C.
        fake_sci = SimpleNamespace(user=lambda uid: None, users={})
        fake_state = SimpleNamespace(sci=fake_sci)
        fake_pub = SimpleNamespace(tip=100, state=fake_state)

        # A
        ctx_a = SimpleNamespace(
            pub=lambda: fake_pub,
            newest_file=lambda: None,
            knobs={"request_life_blocks": 10},
            params=SimpleNamespace(SNAP_AGE_BLOCKS=10),
        )
        pa = os.path.join(td, "a.json")
        sa = a_store.Store(ctx_a, path=pa)
        assert sa.note_tip(100, tip_id=b"\xaa" * 32, reorg_depth=6) is True
        sa.keep[7] = SimpleNamespace(uid=7, made=90, obj=SimpleNamespace(addr=b"\x01" * 32), raw=b"k")
        # Switch to a different tip at the same height 100: must return False and preserve keep even if maintain() runs.
        assert sa.note_tip(100, tip_id=b"\xbb" * 32, reorg_depth=6) is False
        assert sa.keep_prune_floor == 106
        sa.maintain(prune_keeps=True)
        assert 7 in sa.keep, "A must defer keep pruning after same-height chain switch"
        # Snapshot build failure inside save() must leave dirty=True.
        sa.dirty = True
        sa.req[99] = SimpleNamespace()  # missing .raw triggers AttributeError during snapshot build
        raised = False
        try:
            sa.save()
        except AttributeError:
            raised = True
        assert raised and sa.dirty is True, "A store must keep dirty=True when snapshot build fails"
        del sa.req[99]
        sa.keep_prune_floor = 999
        sa.dirty = True
        sa.save()
        sa2 = a_store.Store(ctx_a, path=pa)
        assert sa2.max_tip == 100 and sa2.max_tip_id == ("bb" * 32) and sa2.keep_prune_floor == 999

        # B
        fake_o = SimpleNamespace(
            knobs={"per_sender_queue": 10, "request_life_blocks": 10},
            params=SimpleNamespace(SNAP_AGE_BLOCKS=10),
            lk=threading.RLock(),
            chain=SimpleNamespace(tip=100, tip_state=lambda: fake_state),
            newest_users=lambda: None,
        )
        pb = os.path.join(td, "b.json")
        sb = b_store.Store(fake_o, pb)
        assert sb.note_tip(100, tip_id=b"\xaa" * 32, reorg_depth=6) is True
        sb.keep[7] = SimpleNamespace(obj=SimpleNamespace(made=90, addr=b"\x01" * 32), raw=b"k")
        assert sb.note_tip(100, tip_id=b"\xbb" * 32, reorg_depth=6) is False
        assert sb.keep_prune_floor == 106
        sb.sweep(prune_keeps=True)
        assert 7 in sb.keep, "B must defer keep pruning after same-height chain switch"
        sb.keep_prune_floor = 999
        sb.dirty = True
        sb.save(force=True)
        sb2 = b_store.Store(fake_o, pb)
        sb2.load()
        assert sb2.max_tip == 100 and sb2.max_tip_id == ("bb" * 32) and sb2.keep_prune_floor == 999

        # C
        fake_fx = SimpleNamespace(
            conf={"data_dir": td},
            chain=SimpleNamespace(tip=100, state=lambda: fake_state),
            newest=None,
            knobs={"request_life_blocks": 10},
            params=SimpleNamespace(SNAP_AGE_BLOCKS=10),
        )
        sc = c_store.Store(fake_fx)
        assert sc.note_tip(100, tip_id=b"\xaa" * 32, reorg_depth=6) is True
        sc.held["keep"][7] = SimpleNamespace(made=90, addr=b"\x01" * 32, raw=b"k")
        # Taller fork switch (tip 101, prev_at_max != aa*32) must also defer keep pruning.
        assert sc.note_tip(101, tip_id=b"\xcc" * 32, prev_at_max=b"\xbb" * 32, reorg_depth=6) is False
        assert sc.keep_prune_floor == 107
        sc.sweep(prune_keeps=True)
        assert 7 in sc.held["keep"], "C must defer keep pruning after fork switch"
        sc.keep_prune_floor = 999
        sc.save()
        sc2 = c_store.Store(fake_fx)
        sc2.load()
        assert sc2.max_tip == 101 and sc2.max_tip_id == ("cc" * 32) and sc2.keep_prune_floor == 999
        # Once chain advances to keep_prune_floor (107) cleanly, pruning resumes.
        sc.keep_prune_floor = 107
        assert sc.note_tip(107, tip_id=b"\xdd" * 32, prev_at_max=b"\xcc" * 32, reorg_depth=6) is True

        # Tip rewind (107 -> 106 -> 107) must raise and persist keep_prune_floor = 113 across A/B/C.
        for st_obj in (sa, sb, sc):
            st_obj.max_tip = 107
            st_obj.max_tip_id = "dd" * 32
            st_obj.keep_prune_floor = 0
            st_obj.dirty = False
            assert st_obj.note_tip(106, tip_id=b"\xee" * 32, reorg_depth=6) is False
            assert st_obj.keep_prune_floor == 113 and st_obj.dirty is True
            assert st_obj.note_tip(107, tip_id=b"\xdd" * 32, reorg_depth=6) is False
            assert st_obj.note_tip(113, tip_id=b"\xff" * 32, prev_at_max=b"\xdd" * 32, reorg_depth=6) is True

        # Fetcher A _can_prune_keeps must never index chain.id_at(prev_max) when tip < prev_max (IndexError guard).
        from fetchers.a import fetcher as a_fet
        fa = a_fet.Fetcher.__new__(a_fet.Fetcher)
        fa.params = SimpleNamespace(GENESIS_HEIGHT=0)
        fa.knobs = {"base_depth": 6}
        fa.store = sa
        sa.max_tip = 200
        sa.max_tip_id = "aa" * 32
        sa.keep_prune_floor = 0
        def _strict_id_at(h):
            if h > 160:
                raise IndexError("list index out of range")
            return b"\xbb" * 32
        fa.chain = SimpleNamespace(
            pub=SimpleNamespace(tip=160, tip_id=b"\xbb" * 32),
            id_at=_strict_id_at,
        )
        assert fa._can_prune_keeps() is False and sa.keep_prune_floor == 206
