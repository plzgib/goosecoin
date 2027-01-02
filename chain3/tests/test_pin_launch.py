"""Tests for node/tools/pin_launch.py safety guards (issue #31, item 2)."""
import importlib.util
import os
import shutil
import sys

import pytest

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOOL = os.path.join(ROOT, "node", "tools", "pin_launch.py")
SEED = "0" * 16 + "a" * 48


def _load_tool(monkeypatch):
    monkeypatch.setattr(sys, "path", list(sys.path))
    spec = importlib.util.spec_from_file_location("pin_launch", TOOL)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _sandbox(mod, monkeypatch, tmp_path):
    """Point pin_launch at temporary copies of pinned.rs, params.py and 06-parameters.md."""
    pinned = tmp_path / "pinned.rs"
    params = tmp_path / "params.py"
    spec_md = tmp_path / "06-parameters.md"
    shutil.copy2(mod.PINNED, pinned)
    shutil.copy2(mod.PARAMS, params)
    shutil.copy2(mod.SPEC, spec_md)
    monkeypatch.setattr(mod, "PINNED", str(pinned))
    monkeypatch.setattr(mod, "PARAMS", str(params))
    monkeypatch.setattr(mod, "SPEC", str(spec_md))
    return pinned, params, spec_md


def _main_args(t, *extra):
    return [
        "--net",
        "goosecoin-main",
        "--genesis-time",
        str(t),
        "--launch-seed",
        SEED,
        "--seed-from",
        "Bitcoin block 930,000",
        *extra,
    ]


def test_past_genesis_time_refused_even_with_repin_and_write(monkeypatch, tmp_path):
    mod = _load_tool(monkeypatch)
    pinned, params, spec_md = _sandbox(mod, monkeypatch, tmp_path)
    before = (pinned.read_text(), params.read_text(), spec_md.read_text())
    now = 1_800_000_000
    for extra in ([], ["--repin"], ["--write"], ["--repin", "--write"]):
        with pytest.raises(SystemExit, match="is in the past"):
            mod.main(_main_args(now - 60, *extra), now=now)
    assert (pinned.read_text(), params.read_text(), spec_md.read_text()) == before


def test_equal_to_now_and_allow_past_dry_runs_do_not_write(monkeypatch, tmp_path, capsys):
    mod = _load_tool(monkeypatch)
    pinned, params, spec_md = _sandbox(mod, monkeypatch, tmp_path)
    before = (pinned.read_text(), params.read_text(), spec_md.read_text())
    now = 1_800_000_000

    # t == now passes the past-time guard without --allow-past.
    mod.main(_main_args(now), now=now)
    out = capsys.readouterr().out
    assert f"goosecoin-main GENESIS_TIME {now} (" in out
    assert "(not written: add --write)" in out

    # Past time with --allow-past works in dry-run mode and prints UTC + CHAIN_ID.
    t = now - 3600
    mod.main(_main_args(t, "--allow-past"), now=now)
    out = capsys.readouterr().out
    assert f"goosecoin-main GENESIS_TIME {t} (" in out
    assert "UTC)" in out
    assert "CHAIN_ID" in out
    assert "(not written: add --write)" in out

    # --allow-past alone does not bypass the already-pinned --write guard.
    with pytest.raises(SystemExit, match="is pinned already"):
        mod.main(_main_args(t, "--allow-past", "--write"), now=now)
    assert (pinned.read_text(), params.read_text(), spec_md.read_text()) == before


def test_repin_readback_write_and_fail_closed(monkeypatch, tmp_path, capsys):
    mod = _load_tool(monkeypatch)
    pinned, params, spec_md = _sandbox(mod, monkeypatch, tmp_path)
    old_t, old_cid = mod.existing_pin_summary("goosecoin-main", "MAIN_GENESIS_TIME", pinned.read_text())
    assert old_t is not None and old_cid is not None and len(old_cid) == 64

    now = 1_800_000_000
    t = now + 3600

    # Already pinned: --write without --repin is refused.
    with pytest.raises(SystemExit, match="is pinned already"):
        mod.main(_main_args(t, "--write"), now=now)

    # Dry-run --repin prints "would replace" with the exact old GENESIS_TIME and CHAIN_ID, without writing.
    before = pinned.read_text()
    mod.main(_main_args(t, "--repin"), now=now)
    out = capsys.readouterr().out
    assert f"repinning goosecoin-main: would replace GENESIS_TIME {old_t} (" in out
    assert f"CHAIN_ID {old_cid}" in out
    assert "(not written: add --write)" in out
    assert pinned.read_text() == before

    # --repin --write prints "replacing" with the exact old pin and writes the temp files.
    mod.main(_main_args(t, "--repin", "--write"), now=now)
    out = capsys.readouterr().out
    assert f"repinning goosecoin-main: replacing GENESIS_TIME {old_t} (" in out
    assert f"CHAIN_ID {old_cid}" in out
    assert "written: pinned.rs, params.py, 06-parameters.md" in out
    assert f"pub const MAIN_GENESIS_TIME: u64 = {t};" in pinned.read_text()
    assert f"\nMAIN_GENESIS_TIME = {t}\n" in params.read_text()
    assert f"`GENESIS_TIME` {t:,} (" in spec_md.read_text()

    # Past time with all three flags (--allow-past --repin --write) is authorized.
    t_past = now - 120
    mod.main(_main_args(t_past, "--allow-past", "--repin", "--write"), now=now)
    assert f"pub const MAIN_GENESIS_TIME: u64 = {t_past};" in pinned.read_text()

    # Unparseable existing pin row fails closed on --repin instead of printing None.
    pinned.write_text(pinned.read_text().replace("chain_id:", "bad_field:"))
    with pytest.raises(SystemExit, match="could not read the existing pin"):
        mod.main(_main_args(t, "--repin", "--write"), now=now)


def test_goosecoin_3_past_and_repin_guards(monkeypatch, tmp_path, capsys):
    mod = _load_tool(monkeypatch)
    pinned, _, _ = _sandbox(mod, monkeypatch, tmp_path)
    old_t, old_cid = mod.existing_pin_summary("goosecoin-3", "LAUNCH_GENESIS_TIME", pinned.read_text())
    assert old_t is not None and old_cid is not None and len(old_cid) == 64

    now = 1_800_000_000
    with pytest.raises(SystemExit, match="is in the past"):
        mod.main(["--net", "goosecoin-3", "--genesis-time", str(now - 1)], now=now)
    with pytest.raises(SystemExit, match="takes no --launch-seed"):
        mod.main(["--net", "goosecoin-3", "--genesis-time", str(now + 60), "--launch-seed", SEED], now=now)

    mod.main(["--net", "goosecoin-3", "--genesis-time", str(now - 60), "--allow-past", "--repin"], now=now)
    out = capsys.readouterr().out
    assert f"repinning goosecoin-3: would replace GENESIS_TIME {old_t} (" in out
    assert f"CHAIN_ID {old_cid}" in out
    assert "(not written: add --write)" in out
