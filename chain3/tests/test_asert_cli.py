"""CI-covered Python CLI & rule-list tests for ASERT_HALF_LIFE (issue #37)."""
import pytest

from goosenode.__main__ import TEST_PARAMS, UsageError, build, parser
from goosenode.net.api import RULE_NAMES, rules_obj


def _build(tmp_path, *extra, net="goosecoin-3-test"):
    return build(parser().parse_args(["--net", net, "--data", str(tmp_path), *extra]))


def test_asert_half_life_boundaries_and_rule_list(tmp_path):
    assert "ASERT_HALF_LIFE" in TEST_PARAMS
    assert "ASERT_HALF_LIFE" in RULE_NAMES

    base = _build(tmp_path)
    assert base["params"].ASERT_HALF_LIFE == 0
    assert rules_obj(base["params"])["ASERT_HALF_LIFE"] == "0"

    for val in (0, 30, 3_600, 1 << 32):
        cfg = _build(tmp_path, "--test-param", f"ASERT_HALF_LIFE={val}")
        assert cfg["params"].ASERT_HALF_LIFE == val
        assert rules_obj(cfg["params"])["ASERT_HALF_LIFE"] == str(val)

    # Respects an overridden BLOCK_TIME lower bound.
    cfg = _build(tmp_path, "--test-param", "BLOCK_TIME=60", "--test-param", "ASERT_HALF_LIFE=60")
    assert cfg["params"].ASERT_HALF_LIFE == 60
    with pytest.raises(UsageError):
        _build(tmp_path, "--test-param", "BLOCK_TIME=60", "--test-param", "ASERT_HALF_LIFE=59")


def test_asert_half_life_invalid_values_and_non_test_net_refused(tmp_path):
    for bad in (
        "29",
        str((1 << 32) + 1),
        str(1 << 64),
        "-1",
        "+30",
        "3.0",
        "",
        "٣٦٠٠",
        "３６００",
        "²",
        "0" * 5000 + "30",
    ):
        with pytest.raises(UsageError):
            _build(tmp_path, "--test-param", f"ASERT_HALF_LIFE={bad}")

    with pytest.raises(UsageError):
        _build(tmp_path, "--test-param", "ASERT_HALF_LIFE=3600", net="goosecoin-3-rehearsal")
