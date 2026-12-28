"""Shapes: strict JSON, hex and decimal strings, keys of a call; the answers of /p2p/ and /api/."""
import time

import pytest

from goosenode.net import wire
from goosenode.net.limits import NetLimits

from harness import call, start


def test_json_nesting_deeper_than_4_is_refused_before_it_is_built():
    t0 = time.monotonic()
    for raw in (b"[" * 1_000_000, b'{"a":' * 200_000, b"[" * 50_000 + b"]" * 50_000, b'{"a":[[[[1]]]]}',
                b'{"a":{"b":{"c":{"d":{}}}}}'):
        with pytest.raises(wire.Refused):
            wire.parse_object(raw, 4)
    assert time.monotonic() - t0 < 1.0
    assert wire.parse_object(b'{"a":[[[1]]]}', 4) == {"a": [[[1]]]}
    # brackets inside strings do not count
    assert wire.parse_object(b'{"a":"[[[[[[[[[[[[[[[["}', 4)
    assert wire.parse_object(b'{"a":"\\"[[[[[[[[[[[[[[[["}', 4)


def _old_check_depth(raw, limit):
    """The scan before the fix of 2026-12-01 (a regex that backtracks quadratically on an unterminated string), kept
    here only to show that the new one refuses and accepts the same valid input."""
    import re
    tokens = re.compile(rb'"[^"\\]*(?:\\.[^"\\]*)*"|[\[\]{}]')
    depth, n = 0, 0
    for m in tokens.finditer(raw):
        c = m.group()
        if len(c) != 1:
            continue
        n += 1
        if n > wire.MAX_TOKENS:
            raise wire.bad("too many brackets")
        if c in b"[{":
            depth += 1
            if depth > limit:
                raise wire.bad("nesting too deep")
        else:
            depth -= 1


def test_json_scan_is_linear_on_an_unterminated_string_full_of_escapes():
    """Review of 2026-12-01 (ReDoS): a body with an unterminated string and many backslash escapes made the bracket
    scan quadratic (32 KB took 4 s and held the GIL). 600 KB of it must now be refused well under a second, both
    as a request body and as an answer read by the client (the same reader)."""
    hostile = [b'{"tx":"' + b'\\"' * 300_000, b'{"a":"' + b"\\\\" * 300_000, b'["' + b'\\"[' * 200_000,
               b'"' + b'\\"' * 300_000, b'{"a":"x' + b'\\u0022' * 100_000]
    for raw in hostile:
        assert len(raw) >= 600_000
        t0 = time.monotonic()
        with pytest.raises(wire.Refused):
            wire.parse_object(raw, 4)
        assert time.monotonic() - t0 < 0.5, raw[:20]
    # the scan alone, on the same bodies, also stays linear
    t0 = time.monotonic()
    for raw in hostile:
        wire.check_depth(raw, 4)
    assert time.monotonic() - t0 < 0.5


def test_json_scan_agrees_with_the_old_one_on_valid_json():
    import json
    import random
    rng = random.Random(1201)
    atoms = ["", "a", "[", "]", "{", "}", "\\", "\"", "\\\"", "[[{", "x\\]"]

    def value(d):
        r = rng.random()
        if d > 7 or r < 0.3:
            return "".join(rng.choice(atoms) for _ in range(rng.randrange(4)))
        if r < 0.65:
            return [value(d + 1) for _ in range(rng.randrange(4))]
        return {f"k{i}": value(d + 1) for i in range(rng.randrange(4))}
    for _ in range(3000):
        raw = json.dumps({"a": value(0)}, separators=(",", ":")).encode()
        for limit in (2, 4, 8):
            outcomes = []
            for fn in (wire.check_depth, _old_check_depth):
                try:
                    fn(raw, limit)
                    outcomes.append("ok")
                except wire.Refused as e:
                    outcomes.append(e.detail)
            assert outcomes[0] == outcomes[1], raw


def test_json_numbers_where_text_is_due_duplicates_and_junk():
    for raw in (b'{"a":1.5}', b'{"a":1e3}', b'{"a":NaN}', b'{"a":Infinity}', b'{"a":1,"a":2}', b"[]", b"3", b'"x"',
                b"null", b'{"a":' + b"9" * 50 + b"}", b'{"a":1} x', b"{'a':1}", b"\xef\xbb\xbf{}", b'{"a":"\xff"}',
                b'{"a":"\\ud800"}x'):
        with pytest.raises(wire.Refused):
            wire.parse_object(raw, 4)
    assert wire.parse_object(b"", 4) == {}
    assert wire.parse_object(b'{"a":12}', 4) == {"a": 12}


def test_hex_is_lowercase_and_even():
    assert wire.hexbytes("ab01", "x") == b"\xab\x01"
    for bad in ("AB01", "abc", "ab 01", "0x01", "gg", "", "ab\n", 5, None, ["ab"], "ab" * 5 + "é"):
        with pytest.raises(wire.Refused):
            wire.hexbytes(bad, "x")
    with pytest.raises(wire.Refused):
        wire.hexbytes("ab" * 31, "x", exact=32)
    with pytest.raises(wire.Refused) as e:
        wire.hexbytes("ab" * 33, "x", maxlen=32)
    assert e.value.status == 413


def test_decimal_strings():
    assert wire.decimal("0", "x") == 0 and wire.decimal("1234", "x") == 1234
    for bad in ("01", "-1", "+1", " 1", "1 ", "1.0", "1e3", "", 5, None, "١", "9" * 30):
        with pytest.raises(wire.Refused):
            wire.decimal(bad, "x")
    with pytest.raises(wire.Refused):
        wire.decimal("3001", "x", 5, 3000)


def test_peer_addresses():
    assert wire.peer_address("http://a.example") == ("http", "a.example", 80)
    assert wire.peer_address("https://a.example:8443") == ("https", "a.example", 8443)
    assert wire.peer_address("http://127.0.0.1:8080") == ("http", "127.0.0.1", 8080)
    assert wire.peer_address("http://[::1]:80")[1] == "::1"
    for bad in ("ftp://a", "http://a/b", "http://u@a", "HTTP://A", "http://a:0", "http://a:99999", "http://", "a.example",
                "http://" + "a" * 130, "http://a.example:80:80", "http://-a.example", 5, None, "http://a b"):
        assert wire.peer_address(bad) is None, bad


@pytest.fixture(scope="module")
def node():
    n = start(limits=NetLimits(RATE_READ=1e6, RATE_POST=1e6))
    yield n
    n.stop()


def post(n, path, obj):
    return call(n.port, "POST", path, obj)


def test_keys_of_a_call_are_exactly_those(node):
    assert post(node, "/p2p/tx", {"tx": "00"})[0] == 200
    for obj in ({}, {"tx": "00", "x": "1"}, {"x": "00"}):
        st, hd, body = post(node, "/p2p/tx", obj)
        assert st == 400 and body["error"] == "bad_request" and body["ok"] is False
    st, hd, body = post(node, "/p2p/tx", {"tx": "AB"})
    assert st == 400 and body["error"] == "bad_hex"
    st, hd, body = post(node, "/p2p/tx", {"tx": 5})
    assert st == 400
    st, hd, body = post(node, "/p2p/locate", {"ids": ["00" * 32] * 65})
    assert st == 413 or st == 400
    st, hd, body = post(node, "/p2p/locate", {"ids": ["00" * 32] * 64})
    assert st == 200 and body["id"] == node.params.CHAIN_ID.hex() and body["height"] == str(node.params.GENESIS_HEIGHT)
    st, hd, body = post(node, "/p2p/headers", {"headers": ["00" * 193]})
    assert st == 400
    st, hd, body = post(node, "/p2p/headers", {"headers": []})
    assert st == 400
    st, hd, body = post(node, "/p2p/headers", {"headers": ["00" * 194]})
    assert st == 200 and body["status"] and body["want"] == ["00" * 32]


def test_query_of_a_call(node):
    for q in ("from=0&count=3001", "from=-1&count=1", "from=01&count=1", "from=0", "count=1&from=0&x=1", "from=0&from=1&count=1",
              "from=0x1&count=1", "from=0&count=1.0", "from=%31&count=%", "FROM=0&count=1"):
        st, hd, body = call(node.port, "GET", "/p2p/headers?" + q)
        assert st == 400, q
    st, hd, body = call(node.port, "GET", "/p2p/headers?from=0&count=3000")
    assert st == 200 and body["headers"] == []
    st, hd, body = call(node.port, "GET", "/p2p/headers?count=3&from=0")
    assert st == 200
    st, hd, body = call(node.port, "GET", "/p2p/blocks?from=0&bytes=4000001")
    assert st == 400
    st, hd, body = call(node.port, "GET", "/p2p/block?id=" + "00" * 31)
    assert st == 400
    st, hd, body = call(node.port, "GET", "/p2p/block?id=" + "00" * 32)
    assert st == 404 and body["error"] == "not_found"


def test_info_answer(node):
    st, hd, b = call(node.port, "GET", "/p2p/info")
    p = node.params
    assert set(b) >= {"proto", "net_id", "chain_id", "versions", "height", "tip", "work", "time", "ready", "agent"}
    assert b["proto"] == 1 and isinstance(b["ready"], bool) and len(b["agent"]) <= 64
    assert len(bytes.fromhex(b["versions"])) == 32
    assert b["time"] == str(node.clock.now()) or abs(int(b["time"]) - node.clock.now()) <= 1
    assert b["work"] == "1" and b["height"] == str(p.GENESIS_HEIGHT)


def test_versions_hash_is_the_formula_of_the_interface(node):
    import hashlib
    import struct
    p = node.params
    data = b"goosecoin|versions|" + struct.pack("<I", len(p.VERSION_SCHEDULE))
    for h, v in p.VERSION_SCHEDULE:
        data += struct.pack("<QH", h, v)
    assert hashlib.sha3_256(data).digest() == node.versions


def test_api_status_account_quote(node):
    st, hd, b = call(node.port, "GET", "/api/status")
    assert st == 200 and b["rules"]["COIN"] == str(node.params.COIN) and b["next_reward"].isdigit()
    assert b["rules"]["ASERT_HALF_LIFE"] == str(node.params.ASERT_HALF_LIFE)
    assert b["alarms"] == [] and b["peers"] == 0 and b["waiting"] == 0 and b["mined"] == "0"
    st, hd, a = call(node.port, "GET", "/api/account?addr=" + "11" * 32)
    assert st == 200 and a["balance"] == "0" and a["nonce"] == "0" and "blacklisted" not in a and a["has_key"] is False
    assert a["vesting"] == [] and a["held"] == [] and "lots" not in a and "claim_key" not in a and "science" not in a
    st, hd, a = call(node.port, "GET", "/api/account?addr=" + "11" * 31)
    assert st == 400
    st, hd, q = call(node.port, "GET", "/api/quote?from=" + "11" * 32 + "&amount=100&fee=10")
    assert st == 200 and q["enough"] is False and q["total"] == "110" and "tax" not in q and q["height"] == "1"
    for bad in ("amount=1&fee=x", "amount=-1&fee=1", "amount=99999999999999999999&fee=1", "amount=1"):
        assert call(node.port, "GET", "/api/quote?from=" + "11" * 32 + "&" + bad)[0] == 400
    assert call(node.port, "GET", "/api/carried?old=" + "22" * 18)[0] == 404           # nothing is carried over


def test_asert_half_life_test_param_and_rule(tmp_path):
    from goosenode.__main__ import TEST_PARAMS, UsageError, build, parser
    from goosenode.net.api import RULE_NAMES, rules_obj

    assert "ASERT_HALF_LIFE" in TEST_PARAMS
    assert "ASERT_HALF_LIFE" in RULE_NAMES
    cfg = build(parser().parse_args([
        "--net", "goosecoin-3-test", "--data", str(tmp_path), "--test-param", "ASERT_HALF_LIFE=3600",
    ]))
    assert cfg["params"].ASERT_HALF_LIFE == 3_600
    assert rules_obj(cfg["params"])["ASERT_HALF_LIFE"] == "3600"
    with pytest.raises(UsageError):
        build(parser().parse_args([
            "--net", "goosecoin-3-test", "--data", str(tmp_path), "--test-param", "ASERT_HALF_LIFE=29",
        ]))


def test_api_tx_answers(node):
    st, hd, b = post(node, "/api/tx", {"tx": "01" * 10})
    assert st == 200 and b["ok"] is True and b["id"] == bytes(range(32)).hex()
    assert post(node, "/api/tx", {"tx": "zz"})[0] == 400
    assert post(node, "/api/tx", {})[0] == 400
    assert call(node.port, "GET", "/api/block?height=5")[0] == 404
    assert call(node.port, "GET", "/api/block")[0] == 400
    assert call(node.port, "GET", "/api/block?height=1&id=" + "00" * 32)[0] == 400
