"""The vector file format: numbers as decimal strings, bytes as lowercase hex, one JSON object per line,
and the conversion between a network object (nets/<name>.json) and goosecoin3 Params. Used by the
generator and by the runner; it holds no scenario."""
import json
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.normpath(os.path.join(HERE, "..")))

from goose3 import statefile  # noqa: E402
from goose3.params import HASHED_U64, MAIN_NET, Params  # noqa: E402

NUMBERS = HASHED_U64 + ("POW_ALGO",)


def n(x):
    """A number of the rulebook as a decimal string."""
    return str(int(x))


def hx(b):
    return bytes(b).hex()


def line(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True) + "\n"


def target_hex(t):
    return t.to_bytes(32, "big").hex()


def net_object(name, p, first_state_bytes, note):
    """The nets/<name>.json object of Params `p` whose first state is the given state file."""
    params = {k: n(getattr(p, k)) for k in NUMBERS}
    params.update(START_TARGET=target_hex(p.START_TARGET), POW_LIMIT=target_hex(p.POW_LIMIT),
                  ADMIN_PK=hx(p.ADMIN_PK), DEV_ADDR=hx(p.DEV_ADDR))
    if p.HEADER_FORMAT != 1:
        # 06 §1: written only when it is not 1, so that the networks of spec/vectors are unchanged
        params["HEADER_FORMAT"] = n(p.HEADER_FORMAT)
    if p.DEV_SHARE != 1:
        # 06 §1: written only when it is not 1, like HEADER_FORMAT
        params["DEV_SHARE"] = n(p.DEV_SHARE)
    if p.LAUNCH_SEED != bytes(32):
        # 06 §1: written only when it is not all zero, like DEV_SHARE
        params["LAUNCH_SEED"] = hx(p.LAUNCH_SEED)
    if p.ASERT_HALF_LIFE != 0:
        # 04 §2, 06 §1 (issue 29): written only when it is not 0, like DEV_SHARE
        params["ASERT_HALF_LIFE"] = n(p.ASERT_HALF_LIFE)
    obj = {"name": name, "net_id": p.NET_ID, "params": params, "genesis_height": n(p.GENESIS_HEIGHT),
            "genesis_time": n(p.GENESIS_TIME),
            "version_schedule": [[n(h), n(v)] for h, v in p.VERSION_SCHEDULE],
            "first_state": hx(first_state_bytes),
            "out": net_out(p), "note": note}
    # 06 §1: only a variant of goosecoin-3-test takes its oracle set from its file; any other network has a launch
    # set, given here so that the first state file can be compared with it (05 §6 item 6)
    if p.NET_ID != "goosecoin-3-test":
        obj["launch_oracles"] = {"k": n(p.ORACLE_K), "keys": [hx(k) for k in p.ORACLE_KEYS]}
    return obj


def net_out(p):
    return {"params_hash": hx(p.PARAMS_HASH), "first_state_root": hx(p.genesis_state_root),
            "first_block": hx(p.genesis_header), "chain_id": hx(p.CHAIN_ID)}


def oracles_of_state_file(data):
    """(k, keys) read from the start of a state file, without any other check."""
    pos = 8 + 4
    pos += 1 + data[pos]
    pos += 24
    k, cnt = data[pos], data[pos + 1]
    pos += 2
    return k, tuple(data[pos + 1312 * i:pos + 1312 * (i + 1)] for i in range(cnt))


def params_from_net(o):
    """Params of a network object. Raises goose3.errors.ParamError when a constraint of 06 §1 fails and
    StateFileError when the first state file is refused. The first state is read with item 6 of 05 §6 left
    out; its root is compared by the caller."""
    q = o["params"]
    fs = bytes.fromhex(o["first_state"])
    k, keys = oracles_of_state_file(fs)
    if "launch_oracles" in o:
        k = int(o["launch_oracles"]["k"])
        keys = tuple(bytes.fromhex(x) for x in o["launch_oracles"]["keys"])
    vals = {name: int(q[name]) for name in NUMBERS}
    vals.update(NET_ID=o["net_id"], START_TARGET=int(q["START_TARGET"], 16), POW_LIMIT=int(q["POW_LIMIT"], 16),
                ADMIN_PK=bytes.fromhex(q["ADMIN_PK"]), DEV_ADDR=bytes.fromhex(q["DEV_ADDR"]),
                GENESIS_HEIGHT=int(o["genesis_height"]), GENESIS_TIME=int(o["genesis_time"]),
                VERSION_SCHEDULE=tuple((int(a), int(b)) for a, b in o["version_schedule"]),
                ORACLE_K=k, ORACLE_KEYS=keys, HEADER_FORMAT=int(q.get("HEADER_FORMAT", "1")),
                DEV_SHARE=int(q.get("DEV_SHARE", "1")), LAUNCH_SEED=bytes.fromhex(q.get("LAUNCH_SEED", "00" * 32)),
                ASERT_HALF_LIFE=int(q.get("ASERT_HALF_LIFE", "0")))
    p = Params(**vals)
    # 05 §5: goosecoin-main takes no first state, not even the empty one it starts from; any other goes on and is refused
    if p.NET_ID == MAIN_NET and fs == statefile.write_state(p, p.genesis_state(), p.GENESIS_HEIGHT):
        return p
    state, h = statefile.read_state(p, fs)
    p = p.replace(FIRST_STATE=state)
    statefile.check_first_state(p, state)
    if h != p.GENESIS_HEIGHT:
        from goose3.errors import StateFileError
        raise StateFileError(6, "the height of the first state is not GENESIS_HEIGHT")
    return p.replace(FIRST_STATE=state)
