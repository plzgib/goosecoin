#!/usr/bin/env python3
"""Writes the vectors of header format 2 (01 §5, 04 §1: the layout stock XMRig mines) from nothing:

    python3 chain3/vecgen/gen_xmrig.py --out spec/vectors-xmrig

They live apart from spec/vectors, so that folder stays exactly what gen.py writes and no format-1 vector
changes. The layout of the folder and every op are those of spec/vectors/README.md; spec/vectors-xmrig/README.md
says what is new. Deterministic, like gen.py."""
import argparse
import json
import os
import random
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.normpath(os.path.join(HERE, "..")))

from vecgen import nets as N, ops  # noqa: E402
from vecgen.fmt import hx, n, target_hex  # noqa: E402
from vecgen.prim import Out  # noqa: E402
from vecgen.scn import Scn, reseal, unmined  # noqa: E402
from vecgen.writer import Writer  # noqa: E402
from goose3 import codec  # noqa: E402
from goose3.chain import Chain  # noqa: E402
from goose3.params import MAX, get_params  # noqa: E402
from goose3.pow import pow_hash  # noqa: E402

SEED = 20261207


def build_nets():
    nets = {}

    def add(net):
        nets[net.name] = net
    xp = get_params("goosecoin-3-xmrig")
    o = N.oracle_set("public3")
    add(N.Net("xmrig", xp, N.first_state(xp, o, {}, (), 0), o,
              "NET_ID goosecoin-3-xmrig: the goosecoin-3 column of 06 §1 with the public test keys, RandomX, "
              "HEADER_FORMAT 2, GENESIS_TIME 1,796,601,600 and the empty first state"))
    add(N.make("xmrig-short", "short rules (the short network of spec/vectors) with HEADER_FORMAT 2, empty first state",
               HEADER_FORMAT=2))
    add(N.make("short", "the short network of spec/vectors (HEADER_FORMAT 1), for comparison"))
    add(N.make("xmrig-deep", "as the deep network of spec/vectors (first block at height 1000 over a deep state) with "
                             "HEADER_FORMAT 2", deep=True, h0=1000, HEADER_FORMAT=2))
    rp = get_params("goosecoin-3-rehearsal")
    add(N.Net("rehearsal", rp, N.first_state(rp, o, {}, (), 0), o,
              "NET_ID goosecoin-3-rehearsal (HEADER_FORMAT 1), as in spec/vectors"))
    return nets


def le(b):
    return int.from_bytes(b, "little")


def be(b):
    return int.from_bytes(b, "big")


# ---------------------------------------------------------------- 06

def net_vectors(o, nets):
    path = "prim/nets.jsonl"
    for name in sorted(nets):
        o.vec(path, "net/" + name, "net", {"net": name},
              "06 §2, §3: the parameter hash (u8(HEADER_FORMAT) appended only when it is 2), the root of the first "
              "state, the first block (190 bytes in format 2) and CHAIN_ID")
    o.vec(path, "net_same_id/short/xmrig-short", "net_same_id", {"a": "short", "b": "xmrig-short"},
          "06 §3: HEADER_FORMAT is hashed when it is 2, so the two networks differ in PARAMS_HASH and CHAIN_ID, "
          "and not in the first state")
    bad = "prim/net-bad.jsonl"

    def variant(name, fmt_, vid, note, key="HEADER_FORMAT"):
        obj = json.loads(json.dumps(nets[name].obj))
        obj.pop("out")
        obj["params"][key] = fmt_
        o.vec(bad, vid, "net_bad", {"net": obj}, note)
    variant("xmrig", "1", "net_bad/xmrig-header-format-1", "06 §1: goosecoin-3-xmrig has HEADER_FORMAT 2")
    variant("xmrig", "2", "net_bad/xmrig-header-format-1-twin", "06 §1: goosecoin-3-xmrig has HEADER_FORMAT 2 (control)")
    variant("rehearsal", "2", "net_bad/rehearsal-header-format-2", "06 §1: goosecoin-3-rehearsal has HEADER_FORMAT 1")
    variant("rehearsal", "1", "net_bad/rehearsal-header-format-2-twin", "06 §1: goosecoin-3-rehearsal has HEADER_FORMAT 1 (control)")
    for v in ("0", "3", "255"):
        variant("xmrig-short", v, f"net_bad/header-format-{v}", "06 §1: HEADER_FORMAT is 1 or 2")
    variant("xmrig-short", "2", "net_bad/header-format-3-twin", "06 §1: HEADER_FORMAT is 1 or 2 (2, control)")
    variant("xmrig-short", "1", "net_bad/header-format-0-twin", "06 §1: HEADER_FORMAT is 1 or 2 (1, control)")
    variant("xmrig", "0", "net_bad/xmrig-dev-share-0", "06 §1: goosecoin-3-xmrig has DEV_SHARE 1 (0 here)", key="DEV_SHARE")
    variant("xmrig", "1", "net_bad/xmrig-dev-share-0-twin", "06 §1: goosecoin-3-xmrig has DEV_SHARE 1 (written out, control)",
            key="DEV_SHARE")


# ---------------------------------------------------------------- 01 §5

def header_vectors(o, rng, nets):
    path = "prim/header.jsonl"
    note = "01 §5: a format-2 header is 190 bytes, the nonce a u32 at byte 39 and prev in two parts (29 and 3 bytes) around it"
    for nm in ("xmrig", "xmrig-short", "xmrig-deep"):
        o.vec(path, f"header/first-block-{nm}", "header", {"net": nm, "bytes": hx(nets[nm].p.genesis_header)},
              "01 §5, 06 §2: the 190 bytes of a format-2 first block, and its block id")
    fixed = {"zeros": bytes(190), "ones": b"\xff" * 190, "counting": bytes(range(190)),
             "nonce-only": bytes(39) + b"\x01\x02\x03\x04" + bytes(147),
             "prev-tail-only": bytes(43) + b"\xa1\xa2\xa3" + bytes(144),
             "max-fields": codec.Header(0xFFFF, (1 << 64) - 1, b"\xaa" * 32, (1 << 64) - 1, b"\xbb" * 32, b"\xcc" * 32,
                                        b"\xdd" * 32, b"\xee" * 32, (1 << 64) - 1, (1 << 32) - 1, fmt=2).encode()}
    for k, raw in fixed.items():
        o.vec(path, f"header/xmrig/{k}", "header", {"net": "xmrig", "bytes": hx(raw)}, note + f" ({k})")
    for i in range(4):
        raw = rng.randbytes(190)
        o.vec(path, f"header/xmrig/random-{i}", "header", {"net": "xmrig", "bytes": hx(raw)}, note)
    for ln in (0, 189, 191, 194):
        o.vec(path, f"header/xmrig/length-{ln}", "header", {"net": "xmrig", "bytes": hx(bytes(range(256))[:ln] if ln < 256 else b"")},
              f"01 §5: {ln} bytes are not a format-2 header (exactly 190)")
    o.vec(path, "header/format-1-net/length-190", "header", {"net": "short", "bytes": hx(bytes(range(190)))},
          "01 §5: 190 bytes are not a format-1 header (exactly 194)")
    o.vec(path, "header/format-1-net/counting-194", "header", {"net": "short", "bytes": hx(bytes(range(194)))},
          "01 §5: the same bytes read in format 1 (the nonce is the last 8 bytes), for comparison")


# ---------------------------------------------------------------- 04 §1

def pow_vectors(o, rng, nets):
    path = "prim/pow.jsonl"
    P = nets["xmrig-short"].p
    found = {"le-meets-be-not": 0, "be-meets-le-not": 0}
    i = 0
    while i < 6 or min(found.values()) < 2:
        hdr = codec.Header(1, 10 + i, rng.randbytes(32), 1000 + i, (MAX >> 4).to_bytes(32, "big"), rng.randbytes(32),
                           rng.randbytes(32), rng.randbytes(32), i, rng.randrange(1 << 32), fmt=2).encode()
        h = pow_hash(P, hdr)
        L, B = le(h), be(h)
        targets = [("le-equal", L), ("le-one-below", L - 1), ("le-one-above", L + 1), ("max", MAX), ("one", 1)]
        if L < B and found["le-meets-be-not"] < 2:
            targets.append(("be-value", B))              # le(h) <= be(h): meets in format 2, a format-1 check would agree
            targets.append(("between-le-and-be", (L + B) // 2))  # meets in format 2; be(h) is above it, so format 1 would not
            found["le-meets-be-not"] += 1
        elif L > B and found["be-meets-le-not"] < 2:
            targets.append(("between-be-and-le", (L + B) // 2))  # be(h) meets it, le(h) does not: refused in format 2
            found["be-meets-le-not"] += 1
        elif i >= 6:
            i += 1
            continue
        for nm, tg in targets:
            if 1 <= tg <= MAX:
                o.vec(path, f"pow/xmrig-short/{i}/{nm}", "pow", {"net": "xmrig-short", "header": hx(hdr), "target": target_hex(tg)},
                      "04 §1: format 2 passes when le(pow_hash) <= be(target); target " + nm)
        i += 1
    xp = nets["xmrig"].p
    E = xp.EPOCH_BLOCKS
    rpath = "prim/pow-randomx.jsonl"
    for j, height in enumerate((1, 2, E - 1, E, E + 1, 2 * E)):
        hdr = codec.Header(1, height, rng.randbytes(32), 1000 + j, (MAX >> 4).to_bytes(32, "big"), rng.randbytes(32),
                           rng.randbytes(32), rng.randbytes(32), j, rng.randrange(1 << 32), fmt=2).encode()
        L = le(pow_hash(xp, hdr))
        for nm, tg in (("le-equal", L), ("le-one-below", L - 1)):
            if tg >= 1:
                o.vec(rpath, f"pow-randomx/xmrig/{j}/{nm}", "pow",
                      {"net": "xmrig", "header": hx(hdr), "target": target_hex(tg), "height": n(height)},
                      f"04 §1: RandomX v1.2.1 (the rx/0 of XMRig) over the 190 header bytes, height {height}; "
                      f"le(pow_hash) against the target")


# ---------------------------------------------------------------- 02 on a format-2 chain

def search(S, want, limit=200_000):
    """A block on the tip whose pow hash satisfies want(le, be, target), found by changing the extranonce and
    nonce (the work check itself is not applied)."""
    blk = S.build()
    hl = S.p.HEADER_LEN
    hdr = codec.decode_header(blk[:hl], 2)
    t = hdr.target_int
    for k in range(limit):
        cand = hdr.with_(extranonce=k // 4096, nonce=k % 4096)
        h = pow_hash(S.p, cand.encode())
        if want(le(h), be(h), t):
            return cand.encode() + blk[hl:]
    raise AssertionError("no such nonce")


def chain_cases(w, nets):
    S = Scn(w, nets["xmrig-deep"], "xmrig-deep-header")
    S.note = "a few valid format-2 blocks on the deep network"
    p = S.p
    A = "header"
    send = lambda wl, to, amt: wl.send(p, to, amt, p.MIN_FEE, nonce=S.state.get(wl.addr).nonce)     # noqa: E731
    S.case(A, "accept/empty-block", S.build(), "02 §1, 01 §5: an empty format-2 block on the first block is valid", expect="accept")
    S.case(A, "accept/send", S.build(txs=[send(S.W[0], S.W[6].addr, 5000)]), "02: a format-2 block with a send", expect="accept")
    S.case(A, "accept/le-meets-be-not",
           search(S, lambda L, B, t: L <= t < B),
           "04 §1: le(pow_hash) <= target < be(pow_hash): valid in format 2 (a format-1 check would refuse it)", expect="accept")
    S.case(A, "E_POW/be-meets-le-not",
           search(S, lambda L, B, t: B <= t < L),
           "04 §1: be(pow_hash) <= target < le(pow_hash): refused in format 2", expect="E_POW")
    S.case(A, "E_POW/unmined", unmined(S, S.build()), "02 §3.1: a nonce whose hash is above the target", expect="E_POW")
    for ln in (0, 1, 100, 189):
        S.case(A, f"E_SIZE/length-{ln}", bytes(ln), f"02 §2.1: {ln} bytes are less than a format-2 header", expect="E_SIZE")
    S.case(A, "E_SIZE/header-cut-by-one", S.build()[:189], "02 §2.1: a valid format-2 block cut to 189 bytes", expect="E_SIZE")
    S.case(A, "E_BODY/length-190-empty-body", S.build()[:190], "02 §1: a block of exactly 190 bytes has an empty body", expect=None)
    good = S.build()
    hdr = codec.decode_header(good[:190], 2)
    as_format_1 = hdr.with_(fmt=1).encode() + good[190:]
    S.case(A, "E_TARGET/format-1-bytes", as_format_1,
           "01 §5, 02 §2.2: the same block written in format 1; read as format 2, its target field holds other bytes",
           expect="E_TARGET")
    tail = bytearray(good)
    tail[44] ^= 1
    S.case(A, "unknown_parent/prev-tail-bit", bytes(tail), "01 §5: one bit of prev's last 3 bytes (offset 44) changed", expect="unknown_parent")
    head = bytearray(good)
    head[20] ^= 1
    S.case(A, "unknown_parent/prev-head-bit", bytes(head), "01 §5: one bit of prev's first 29 bytes (offset 20) changed", expect="unknown_parent")
    nt = S.chain.headers.next_target()
    S.case(A, "E_TARGET/2.7-next-minus-1", reseal(S, good, target=(nt - 1).to_bytes(32, "big")),
           "02 §2.7: the target must equal next_target(P)", expect="E_TARGET")
    S.case(A, "E_TIME/same-as-parent", reseal(S, good, time=S.chain.headers.tip_time), "02 §2.6", expect="E_TIME")
    S.extend()
    S.extend(txs=[send(S.W[0], S.W[6].addr, 5000)])
    S.case(A, "accept/third-block", S.build(), "02: a third format-2 block", expect="accept")
    S.extend()
    S.finish()


def retarget_chain(w, nets):
    """chains/xmrig-short-retarget: 80 format-2 blocks with uneven times, past the retarget window."""
    S = Scn(w, nets["xmrig-short"], "xmrig-short-retarget")
    S.note = "80 format-2 blocks with times 1 to 90 seconds apart: the retarget of 04 §2 in format 2"
    rng = random.Random(SEED + 1)
    for _ in range(80):
        S.extend(time=S.chain.headers.tip_time + rng.randint(1, 90))
    S.finish()


def generate(out):
    w = Writer()
    nets = build_nets()
    objs = {name: net.obj for name, net in nets.items()}
    ctx = ops.Ctx(objs)
    for name, net in sorted(nets.items()):
        w.text(f"nets/{name}.json", json.dumps(net.obj, sort_keys=True, indent=1) + "\n")
    o = Out(w, ctx)
    rng = random.Random(SEED)
    w.seeds.append(SEED)
    net_vectors(o, nets)
    header_vectors(o, rng, nets)
    pow_vectors(o, rng, nets)
    chain_cases(w, nets)
    retarget_chain(w, nets)
    return w.finish(out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    t = time.time()
    m = generate(a.out)
    print(f"wrote {m['total']} vectors in {len(m['files'])} files in {time.time() - t:.0f} s")


if __name__ == "__main__":
    main()
