"""Primitive vectors (no chain): hashes, keys, signatures, layouts, targets, work, networks, state files."""
import random
import struct

from . import ops
from .fmt import hx, n, target_hex
from goose3 import codec, crypto, records, statefile
from goose3.hashing import KINDS, address_of
from goose3.params import (BURN, HASHED_U64, MAX, POOL, VAULT, params_for_test)
from goose3.pow import epoch_key
from goose3.state import State
from . import fmt, nets as N

SEED = 20260101


class Out:
    """Adds vectors to a Writer, filling "out" with the library."""

    def __init__(self, w, ctx):
        self.w, self.ctx = w, ctx

    def vec(self, path, vid, op, inp, note, out=None):
        if out is None:
            out = ops.SIMPLE[op](self.ctx, inp)
        out = dict(out)
        info = out.pop("info", None)
        v = {"id": vid, "op": op, "in": inp, "out": out, "note": note}
        if info is not None:
            v["info"] = info
        self.w.add(path, v)
        return out


def gen(w, ctx, nets):
    rng = random.Random(SEED)
    o = Out(w, ctx)
    hashes(o, rng)
    addresses(o, rng)
    keys_and_signatures(o, rng, nets)
    layouts(o, rng, nets)
    bodies(o, rng, nets)
    records_vectors(o, rng, nets)
    targets(o, rng, nets)
    pow_vectors(o, rng, nets)
    nets_vectors(o, nets)
    state_files(o, rng, nets)
    leaves(o, rng, nets)


# ---------------------------------------------------------------- 01 §2

def hashes(o, rng):
    datas = [("empty", b""), ("one-byte", b"a"), ("pattern-100", bytes(range(100))), ("long-3000", rng.randbytes(3000))]
    for net_id in ("goosecoin-3-test", "goosecoin-3", "x"):
        for kind in KINDS:
            for dn, d in datas:
                o.vec("prim/hash.jsonl", f"hash/{net_id}/{kind}/{dn}", "hash",
                      {"net_id": net_id, "kind": kind, "data": hx(d)},
                      f"01 §2: H({kind}, data) = SHA3-256(u8(len(tag)) || tag || data), tag = NET_ID/{kind}; data {dn}")
    # the tag is longer than one byte of length can hold only above 255 bytes: 20 kinds with a 1-byte length
    o.vec("prim/hash.jsonl", "hash/long-net-id/block/empty", "hash",
          {"net_id": "n" * 200, "kind": "block", "data": ""}, "01 §2: a tag of 206 bytes still has a one-byte length")


def addresses(o, rng):
    for i in range(8):
        pk = rng.randbytes(1312)
        o.vec("prim/address.jsonl", f"address/random-{i}", "address", {"pk": hx(pk)},
              "01 §3: A(pk) = SHA3-256(ASCII(\"goosecoin|addr|\") || pk), whatever the network")
    for nm, pk in (("zeros", bytes(1312)), ("ones", b"\xff" * 1312)):
        o.vec("prim/address.jsonl", f"address/{nm}", "address", {"pk": hx(pk)}, "01 §3: the address of an extreme key")
    cases = {
        "burn": BURN, "pool": POOL, "vault": VAULT, "last-reserved": bytes(31) + b"\xff",
        "first-not-reserved": bytes(30) + b"\x01\x00", "high-byte-first": b"\x01" + bytes(31),
        "all-ones": b"\xff" * 32, "goosecoin-2-prefix": b"goosecoin-2/\x00\x00" + bytes(18),
        "plain-random": rng.randbytes(32),
    }
    for nm in sorted(cases):
        a = cases[nm]
        o.vec("prim/address.jsonl", f"addr_class/{nm}", "addr_class", {"addr": hx(a)},
              "01 §3: reserved when the first 31 bytes are zero, otherwise plain (an address that starts with "
              "ASCII(\"goosecoin-2/\") is plain too: goosecoin-3 carries nothing over)")


# ---------------------------------------------------------------- 01 §4

CTX_NAMES = ("tx", "admin", "snap", "bind", "agree", "keep")


def keys_and_signatures(o, rng, nets):
    secrets = [("test-key", bytes(31) + b"\x01")] + [(f"oracle-{k}", bytes(31) + bytes([k])) for k in (2, 3, 4, 5)] + \
              [("zeros", bytes(32)), ("ones", b"\xff" * 32)] + [(f"random-{i}", rng.randbytes(32)) for i in range(4)]
    for nm, s in secrets:
        o.vec("prim/keys.jsonl", f"wallet_keys/{nm}", "wallet_keys", {"secret": hx(s)},
              "01 §4: xi = SHA3-256(\"goosecoin|mldsa44|\" || secret), ML-DSA-44 KeyGen_internal(xi)")
    pk0, sk0 = crypto.wallet_keys(secrets[0][1])
    ctxs = [(c, ("goosecoin-3-test/" + c).encode()) for c in CTX_NAMES]
    msgs = [("empty", b""), ("short", b"goosecoin"), ("long", rng.randbytes(1500))]
    for cn, ctx in ctxs:
        for mn, m in msgs:
            o.vec("prim/mldsa.jsonl", f"mldsa_sign/{cn}/{mn}", "mldsa_sign",
                  {"secret": hx(secrets[0][1]), "msg": hx(m), "ctx": hx(ctx)},
                  f"01 §4: ML-DSA-44 signature with the 32 random bytes zero, context goosecoin-3-test/{cn}")
    o.vec("prim/mldsa.jsonl", "mldsa_sign/empty-context", "mldsa_sign",
          {"secret": hx(secrets[1][1]), "msg": hx(b"m"), "ctx": ""}, "01 §4: an empty context")
    o.vec("prim/mldsa.jsonl", "mldsa_sign/context-255", "mldsa_sign",
          {"secret": hx(secrets[1][1]), "msg": hx(b"m"), "ctx": hx(b"c" * 255)}, "01 §4: the longest context, 255 bytes")
    # verify: one good signature and the ways to break it
    ctx = ctxs[0][1]
    msg = b"verify me"
    sig = crypto.sign(sk0, msg, ctx)

    def ver(vid, pk, m, c, s, note):
        o.vec("prim/mldsa.jsonl", "mldsa_verify/" + vid, "mldsa_verify",
              {"pk": hx(pk), "msg": hx(m), "ctx": hx(c), "sig": hx(s)}, note)

    def flip(x, i, bit=0):
        return x[:i] + bytes([x[i] ^ (1 << bit)]) + x[i + 1:]
    ver("good", pk0, msg, ctx, sig, "01 §4: a signature that verifies")
    for cn, c in ctxs:
        s = crypto.sign(sk0, msg, c)
        ver("good-" + cn, pk0, msg, c, s, f"01 §4: a good signature under the context {cn}")
        ver("wrong-context-" + cn, pk0, msg, ctx if c != ctx else ctxs[1][1], s,
            f"01 §4: a signature made under context {cn} offered under another")
    for i in (0, 1, 31, 32, 1000, 2000, 2419):
        ver(f"sig-bit-{i}", pk0, msg, ctx, flip(sig, i, i % 8), "01 §4: one bit of the signature flipped")
    for i in (0, 5):
        ver(f"msg-bit-{i}", pk0, flip(msg, i), ctx, sig, "01 §4: one bit of the message flipped")
    ver("msg-appended", pk0, msg + b"\x00", ctx, sig, "01 §4: a byte appended to the message")
    ver("msg-empty", pk0, b"", ctx, sig, "01 §4: the message dropped")
    ver("ctx-bit", pk0, msg, flip(ctx, 0), sig, "01 §4: one bit of the context flipped")
    ver("ctx-empty", pk0, msg, b"", sig, "01 §4: an empty context")
    ver("ctx-too-long", pk0, msg, b"c" * 256, sig, "01 §4: a context of 256 bytes is not allowed")
    for i in (0, 700, 1311):
        ver(f"pk-bit-{i}", flip(pk0, i, 1), msg, ctx, sig, "01 §4: one bit of the key flipped")
    ver("other-key", secrets[1][1] and crypto.wallet_keys(secrets[1][1])[0], msg, ctx, sig, "01 §4: the key of another wallet")
    ver("sig-short", pk0, msg, ctx, sig[:-1], "01 §4: a signature of 2,419 bytes")
    ver("sig-long", pk0, msg, ctx, sig + b"\x00", "01 §4: a signature of 2,421 bytes")
    ver("sig-empty", pk0, msg, ctx, b"", "01 §4: an empty signature")
    ver("pk-short", pk0[:-1], msg, ctx, sig, "01 §4: a key of 1,311 bytes")
    ver("pk-long", pk0 + b"\x00", msg, ctx, sig, "01 §4: a key of 1,313 bytes")
    ver("sig-zeros", pk0, msg, ctx, bytes(2420), "01 §4: a signature of zero bytes")
    ver("sig-ones", pk0, msg, ctx, b"\xff" * 2420, "01 §4: a signature of 0xff bytes")


# ---------------------------------------------------------------- 01 §5 to §7

def rand_sig(rng):
    return rng.randbytes(2420)


def layouts(o, rng, nets):
    path = "prim/layout.jsonl"
    for nm in ("goosecoin-3-test", "deep"):
        net = nets[nm]
        p = net.p
        hdr = p.genesis_header
        o.vec(path, f"header/first-block-{nm}", "header", {"net_id": p.NET_ID, "bytes": hx(hdr)},
              "01 §5: the 194 bytes of a first block, and its block id (06 §2)")
    hdrs = {
        "zeros": bytes(194), "ones": b"\xff" * 194, "counting": bytes(range(194)),
        "max-fields": codec.Header(0xFFFF, (1 << 64) - 1, b"\xaa" * 32, (1 << 64) - 1, b"\xbb" * 32, b"\xcc" * 32,
                                   b"\xdd" * 32, b"\xee" * 32, (1 << 64) - 1, (1 << 64) - 1).encode(),
        "one": codec.Header(1, 1, b"\x01" * 32, 1, (MAX >> 4).to_bytes(32, "big"), b"\x02" * 32, b"\x03" * 32,
                            b"\x04" * 32, 5, 6).encode(),
    }
    for nm in sorted(hdrs):
        o.vec(path, "header/" + nm, "header", {"net_id": "goosecoin-3-test", "bytes": hx(hdrs[nm])},
              "01 §5: u16 version, u64 height, prev, u64 time, target, miner, body_root, state_root, u64 extranonce, u64 nonce, all little-endian")
    for ln in (0, 1, 193, 195, 388):
        o.vec(path, f"header/length-{ln}", "header", {"net_id": "goosecoin-3-test", "bytes": hx(bytes(ln))},
              "01 §5: a header is exactly 194 bytes")
    o.vec(path, "header/other-network-id", "header", {"net_id": "goosecoin-3", "bytes": hx(hdrs["one"])},
          "01 §5: the block id depends on NET_ID through the tag")
    # transactions
    P = nets["short"].p
    pk = rng.randbytes(1312)
    a1, a2 = rng.randbytes(32), rng.randbytes(32)
    txs = {
        "send-nonce0-with-key": codec.Send(a1, a2, 5, 10_000, 0, pk, rand_sig(rng)),
        "send-nonce1-no-key": codec.Send(a1, a2, (1 << 64) - 1, (1 << 64) - 1, 1, None, rand_sig(rng)),
        "send-max-nonce": codec.Send(a1, POOL, 1, 0, (1 << 64) - 1, None, rand_sig(rng)),
        "oracle-set-3": codec.OracleSet(4, 2, sorted(rng.randbytes(1312) for _ in range(3)), rand_sig(rng)),
        "oracle-set-1": codec.OracleSet(0, 1, [rng.randbytes(1312)], rand_sig(rng)),
    }
    sizes = {}
    for nm in sorted(txs):
        raw = txs[nm].encode()
        sizes[nm] = len(raw)
        out = o.vec(path, "tx/" + nm, "tx", {"net": "short", "bytes": hx(raw)},
                    "01 §7: one transaction of this type, its fields, tx hash and txid")
        assert out["ok"]
    assert sizes["send-nonce1-no-key"] == 2509 and sizes["send-nonce0-with-key"] == 3821
    assert sizes["oracle-set-3"] == 6367
    base = txs["send-nonce0-with-key"].encode()
    for ln in (0, 1, 88, 89, 90, 1000, 3820, 3822):
        raw = (base + bytes(8))[:ln]
        o.vec(path, f"tx/send-cut-{ln}", "tx", {"net": "short", "bytes": hx(raw)},
              "01 §7.1: a send is 3,821 bytes with the key; anything else does not frame")
    for ty in (0x00, 0x02, 0x03, 0x05, 0x10, 0x1F, 0x20, 0xFF):
        o.vec(path, f"tx/unknown-type-{ty:02x}", "tx", {"net": "short", "bytes": hx(bytes([ty]) + bytes(200))},
              "01 §7, §8 rule 2: an unknown transaction type has no layout")
    os_ = txs["oracle-set-3"].encode()
    for ln in (len(os_) - 1, len(os_) + 1, 20):
        o.vec(path, f"tx/oracle-set-length-{ln}", "tx", {"net": "short", "bytes": hx((os_ + b"\x00")[:ln])},
              "01 §7.4: an oracle set entry that is off in length does not frame")
    zero_count = bytes([0x04]) + struct.pack("<Q", 0) + bytes([1, 0]) + rand_sig(rng)
    o.vec(path, "tx/oracle-set-count-0", "tx", {"net": "short", "bytes": hx(zero_count)},
          "01 §8: a count of 0 frames; it is a content fault (rule 7), see the body vectors")
    # snapshots
    base_snap = codec.Snapshot(1000, 50, [(1, a1, 0), (7, a2, 2)], [(1, 99, 79), (7, (1 << 63) - 1, 0)], 0b101,
                               [rand_sig(rng), rand_sig(rng)], rng.randbytes(32))
    for nm, sn in (("full", base_snap), ("empty", codec.Snapshot(0, 0)),
                   ("eight-signers", codec.Snapshot(5, 4, [], [], 0xFF, [rand_sig(rng) for _ in range(8)]))):
        o.vec(path, "snapshot/" + nm, "snapshot", {"net": "short", "bytes": hx(sn.encode())},
              "08 §3.2: the layout of a snapshot, 60 bytes when empty, with one signature for each set bit of signers")
    raw = base_snap.encode()
    for ln in (0, 59, 60, len(raw) - 1, len(raw) + 1):
        o.vec(path, f"snapshot/length-{ln}", "snapshot", {"net": "short", "bytes": hx((raw + b"\x00")[:ln])},
              "08 §3.2: a snapshot that is cut or has a byte too many does not frame")
    wrong_sigs = codec.Snapshot(1, 1, [], [], 0b11, [rand_sig(rng)])
    o.vec(path, "snapshot/missing-signature", "snapshot", {"net": "short", "bytes": hx(wrong_sigs.encode())},
          "08 §3.2: signers has two bits set but one signature follows")
    ver2 = codec.Snapshot(1, 1, ver=2, kind=3, project=9)
    o.vec(path, "snapshot/ver-kind-project-any", "snapshot", {"net": "short", "bytes": hx(ver2.encode())},
          "01 §8 rule 7: ver, kind and project are content rules, so this still frames")
    # hex
    for nm, t in (("lower", "00ff10"), ("upper", "00FF10"), ("odd", "abc"), ("prefix", "0x00"), ("blank", "00 ff"),
                  ("empty", ""), ("g", "zz"), ("newline", "00\n"), ("mixed", "aB")):
        o.vec(path, "hex/" + nm, "hex", {"text": t}, "01 §10: lowercase hex, even length, nothing else; anything else is rejected")


# ---------------------------------------------------------------- 01 §8

def raw_split(entries):
    return struct.pack("<I", len(entries)) + b"".join(a + struct.pack("<I", w) for a, w in entries)


def raw_sci(ver, snaps):
    return bytes([ver]) + struct.pack("<I", len(snaps)) + b"".join(snaps)


def raw_body(split=b"\x00\x00\x00\x00", sci=None, txs=(), tx_count=None):
    sci = raw_sci(1, []) if sci is None else sci
    return split + sci + struct.pack("<I", len(txs) if tx_count is None else tx_count) + b"".join(txs)


def bodies(o, rng, nets):
    path = "prim/body.jsonl"
    for vid, raw, note, version, nt in body_cases(nets, rng):
        o.vec(path, "body/" + vid, "body", {"net": nt, "version": n(version), "bytes": hx(raw)}, note)


def body_cases(nets, rng):
    """[(id, raw body, note, version, net)] of the body vectors."""
    items = []
    net = "small-limits"
    P = nets[net].p
    addr = lambda i: bytes([0x40 + i]) * 32          # noqa: E731
    sig = lambda: rng.randbytes(2420)                # noqa: E731
    small = lambda: codec.Send(addr(1), addr(2), 1, 10_000, 1, None, sig()).encode()      # noqa: E731  2,509 bytes

    def case(vid, raw, note, version=1, nt=net):
        items.append((vid, raw, note, version, nt))

    snap = lambda **k: codec.Snapshot(k.pop("t", 10), k.pop("b", 5), **k).encode()   # noqa: E731
    case("empty-body", raw_body(), "01 §6: the smallest body, 13 bytes: no split, no snapshot, no transactions")
    case("one-split", raw_body(raw_split([(addr(1), 1)])), "01 §6.1: a split entry is 36 bytes")
    case("split-max", raw_body(raw_split([(addr(i), 100) for i in range(4)])), "01 §8 rule 5: MAX_SPLIT members, MAX_WEIGHT weight")
    case("snapshot-empty", raw_body(sci=raw_sci(1, [snap()])), "01 §6.2: a snapshot of 60 bytes")
    case("txs-max", raw_body(txs=[small() for _ in range(3)]), "01 §8 rule 5: MAX_TXS transactions")
    # E_BODY: framing
    case("no-bytes", b"", "01 §8: an empty body cannot be framed")
    case("short-12", raw_body()[:12], "01 §8 rule 3: the transaction count runs past the end")
    case("trailing-byte", raw_body() + b"\x00", "01 §8 rule 4: a byte after the last transaction")
    case("trailing-after-tx", raw_body(txs=[small()]) + b"\x01", "01 §8 rule 4")
    case("split-count-huge", struct.pack("<I", 2**32 - 1) + raw_sci(1, []) + b"\x00" * 4, "01 §8 rule 1: a count that cannot fit is refused before memory is reserved")
    case("split-count-fits-not", struct.pack("<I", 2) + addr(1) + struct.pack("<I", 1) + raw_sci(1, []) + b"\x00" * 4,
         "01 §8 rule 1: two split entries need 72 bytes and fewer remain")
    case("split-count-passes-rule-1-then-runs-out", struct.pack("<I", 1) + addr(1)[:30], "01 §8 rule 3: the entry runs past the end")
    case("sci-version-0", raw_body(sci=raw_sci(0, [])), "01 §8 rule 2: sci_version 0 is not known")
    case("sci-version-2", raw_body(sci=raw_sci(2, [])), "01 §8 rule 2: sci_version 2 is not known in version 1")
    case("sci-version-255", raw_body(sci=raw_sci(255, [])), "01 §8 rule 2")
    case("snapshot-count-huge", b"\x00" * 4 + b"\x01" + struct.pack("<I", 2**32 - 1) + b"\x00" * 4, "01 §8 rule 1: 60 bytes each")
    case("snapshot-count-2-fits-not", b"\x00" * 4 + b"\x01" + struct.pack("<I", 2) + snap() + b"\x00" * 4,
         "01 §8 rule 1: two snapshots need 120 bytes")
    sn = bytearray(snap())
    sn[-5:-1] = struct.pack("<I", 0)
    case("snapshot-confirm-count-huge", raw_body(sci=raw_sci(1, [bytes(snap(confirms=[]))[:50] + struct.pack("<I", 2**32 - 1) + b"\x00" * 5])),
         "01 §8 rule 1: a confirm count that cannot fit (37 bytes each)")
    case("snapshot-entry-count-huge", raw_body(sci=raw_sci(1, [snap()[:55] + struct.pack("<I", 2**32 - 1) + b"\x00"])),
         "01 §8 rule 1: an entry count that cannot fit (16 bytes each)")
    case("snapshot-missing-signature", raw_body(sci=raw_sci(1, [snap()[:-1] + b"\x01"])),
         "01 §8 rule 3: signers has a bit set and the 2,420 bytes of the signature are not there")
    case("snapshot-cut", raw_body(sci=raw_sci(1, [snap()[:30]])), "01 §8 rule 3: the snapshot runs past the end")
    case("tx-count-huge", raw_body(tx_count=2**32 - 1), "01 §8 rule 1: 2,431 bytes each at least")
    case("tx-count-2-with-one", raw_body(txs=[small()], tx_count=2), "01 §8 rule 1: two transactions need 4,862 bytes")
    case("tx-count-1-with-2430-bytes", raw_body(txs=[bytes([4]) + bytes(2429)], tx_count=1), "01 §8 rule 1: one byte short of the smallest transaction")
    case("tx-count-0-with-bytes", raw_body(txs=[small()], tx_count=0), "01 §8 rule 4: bytes left over")
    for ty in (0x00, 0x02, 0x03, 0x05, 0x10, 0xFF):
        case(f"tx-unknown-type-{ty:02x}", raw_body(txs=[bytes([ty]) + bytes(2430)]), "01 §8 rule 2: unknown transaction type (0x02 and 0x03 are not used)")
    send0 = codec.Send(addr(1), addr(2), 5, 10_000, 0, rng.randbytes(1312), sig()).encode()
    case("send-key-cut", raw_body(txs=[send0[:1000]], tx_count=1), "01 §8 rule 3: the key runs past the end")
    osb = codec.OracleSet(0, 1, [rng.randbytes(1312)], sig()).encode()
    case("oracle-set-keys-cut", raw_body(txs=[osb[:1000]], tx_count=1), "01 §8 rule 3: the key list runs past the end")
    # E_CANON: content (the framing succeeds, the body root exists)
    A = [addr(i) for i in range(6)]
    case("split-not-ascending", raw_body(raw_split([(A[1], 1), (A[0], 1)])), "01 §8 rule 6: the split is not ascending")
    case("split-twice", raw_body(raw_split([(A[1], 1), (A[1], 1)])), "01 §8 rule 6: the same address twice")
    case("split-byte-order-signed", raw_body(raw_split([(b"\x80" + bytes(31), 1), (b"\x7f" + bytes(31), 1)])),
         "01 §8 rule 6: addresses are ordered as unsigned bytes: 0x80 is above 0x7f, so this order is wrong")
    case("split-byte-order-unsigned-ok", raw_body(raw_split([(b"\x7f" + bytes(31), 1), (b"\x80" + bytes(31), 1)])),
         "01 §8 rule 6: 0x7f before 0x80 is ascending")
    case("split-late-byte-ok", raw_body(raw_split([(bytes(31) + b"\x01", 1), (bytes(31) + b"\x02", 1)])),
         "01 §8 rule 6: addresses that differ only in the last byte")
    case("split-late-byte-wrong", raw_body(raw_split([(bytes(31) + b"\x02", 1), (bytes(31) + b"\x01", 1)])),
         "01 §8 rule 6: addresses that differ only in the last byte, descending")
    case("weight-0", raw_body(raw_split([(A[0], 0)])), "01 §8 rule 7: weight 0")
    case("weight-max", raw_body(raw_split([(A[0], 100)])), "01 §8 rule 7: weight MAX_WEIGHT is allowed")
    case("weight-max-plus-1", raw_body(raw_split([(A[0], 101)])), "01 §8 rule 7: weight above MAX_WEIGHT")
    case("split-5-of-4", raw_body(raw_split([(A[i], 1) for i in range(5)])), "01 §8 rule 5: one split entry above MAX_SPLIT")
    case("snapshots-2", raw_body(sci=raw_sci(1, [snap(), snap()])), "01 §8 rule 5: at most one snapshot")
    case("txs-4-of-3", raw_body(txs=[small() for _ in range(4)]), "01 §8 rule 5: one transaction above MAX_TXS")
    conf = lambda i, how=0, u=None: (i if u is None else u, A[i % 6], how)    # noqa: E731
    case("confirms-4-ok", raw_body(sci=raw_sci(1, [snap(confirms=[conf(i) for i in range(1, 5)])])), "01 §8 rule 5: MAX_SNAP_CONFIRMS confirms")
    case("confirms-5-of-4", raw_body(sci=raw_sci(1, [snap(confirms=[conf(i) for i in range(1, 6)])])), "01 §8 rule 5")
    ent = lambda i, m=1, t=79: (i, m, t)                                      # noqa: E731
    case("entries-4-ok", raw_body(sci=raw_sci(1, [snap(entries=[ent(i) for i in range(1, 5)])])), "01 §8 rule 5: MAX_SNAP_ENTRIES entries")
    case("entries-5-of-4", raw_body(sci=raw_sci(1, [snap(entries=[ent(i) for i in range(1, 6)])])), "01 §8 rule 5")
    for nm, kw in (("ver-0", dict(ver=0)), ("ver-2", dict(ver=2)), ("kind-0", dict(kind=0)), ("kind-2", dict(kind=2)),
                   ("project-0", dict(project=0)), ("project-2", dict(project=2))):
        case("snapshot-" + nm, raw_body(sci=raw_sci(1, [snap(**kw)])), "01 §8 rule 7 and 08 §4.1: ver, kind and project must be 1")
    case("confirm-user-0", raw_body(sci=raw_sci(1, [snap(confirms=[conf(0, 0, 0)])])), "01 §8 rule 7: a confirm's user_id is at least 1")
    case("confirm-how-3", raw_body(sci=raw_sci(1, [snap(confirms=[conf(1, 3)])])), "01 §8 rule 7: how is 0, 1 or 2")
    case("confirm-how-255", raw_body(sci=raw_sci(1, [snap(confirms=[conf(1, 255)])])), "01 §8 rule 7")
    case("confirm-how-2-ok", raw_body(sci=raw_sci(1, [snap(confirms=[conf(1, 2)])])), "01 §8 rule 7: how 2 is allowed")
    case("confirms-not-ascending", raw_body(sci=raw_sci(1, [snap(confirms=[conf(2), conf(1)])])), "01 §8 rule 6")
    case("confirms-same-user-twice", raw_body(sci=raw_sci(1, [snap(confirms=[conf(1), (1, A[2], 0)])])), "01 §8 rule 6")
    case("confirms-ascending-by-number-not-bytes",
         raw_body(sci=raw_sci(1, [snap(confirms=[(1, A[0], 0), (255, A[1], 0), (256, A[2], 0), (65535, A[3], 0)])])),
         "01 §8 rule 6: user IDs are ordered as numbers: 255, 256 and 65535 ascend (their bytes do not)")
    case("confirms-ascending-by-bytes-not-number",
         raw_body(sci=raw_sci(1, [snap(confirms=[(256, A[0], 0), (255, A[1], 0)])])),
         "01 §8 rule 6: 256 (00 01 00 00) sorts before 255 (ff 00 00 00) by bytes but is not ascending by number")
    case("entries-ascending-by-number-not-bytes",
         raw_body(sci=raw_sci(1, [snap(entries=[ent(1), ent(255), ent(256), ent(65536)])])), "01 §8 rule 6: entries ascend by number")
    case("entries-ascending-by-bytes-not-number",
         raw_body(sci=raw_sci(1, [snap(entries=[ent(65536), ent(65535)])])), "01 §8 rule 6")
    case("entries-user-2-pow-32-minus-1", raw_body(sci=raw_sci(1, [snap(entries=[ent(1), ent(2**32 - 1)])])),
         "01 §8 rule 6: the largest user ID is last")
    case("entries-not-ascending", raw_body(sci=raw_sci(1, [snap(entries=[ent(2), ent(1)])])), "01 §8 rule 6")
    case("entries-same-user-twice", raw_body(sci=raw_sci(1, [snap(entries=[ent(1), ent(1)])])), "01 §8 rule 6")
    case("entry-user-0-is-canonical", raw_body(sci=raw_sci(1, [snap(entries=[ent(0)])])),
         "08 §4.1: an entry's user_id has no content rule (check f refuses user 0 later)")
    case("milli-max", raw_body(sci=raw_sci(1, [snap(entries=[ent(1, 2**63 - 1)])])), "01 §8 rule 7: milli 2^63 - 1 is allowed")
    case("milli-2-pow-63", raw_body(sci=raw_sci(1, [snap(entries=[ent(1, 2**63)])])), "01 §8 rule 7: milli above 2^63 - 1")
    case("milli-max-u64", raw_body(sci=raw_sci(1, [snap(entries=[ent(1, 2**64 - 1)])])), "01 §8 rule 7")
    keys = sorted(rng.randbytes(1312) for _ in range(5))

    def osraw(k, ks, nonce=0, sg=sig):
        return bytes([4]) + struct.pack("<Q", nonce) + bytes([k, len(ks)]) + b"".join(ks) + sg()
    # The oracle set cases take their signatures from a generator of their own. Before every set became 2 of 3,
    # twelve oracle set cases stood here (ok, count-4-ok, count-5-of-4, count-0, k-0, k-above-count,
    # keys-descending, keys-equal, keys-unsigned-order-ok, keys-signed-order, keys-late-byte-ok and
    # keys-late-byte-wrong), and each drew one signature from the shared generator. The loop below draws those
    # 12 signatures and throws them away, so that the shared generator is where it was when sizes-send-2509 and
    # every vector after it draw from it, and those vectors stay byte for byte the same.
    ors = random.Random(SEED + 12)
    orsig = lambda: ors.randbytes(2420)              # noqa: E731
    for _ in range(12):
        sig()
    case("oracle-set-ok", raw_body(txs=[osraw(2, keys[:3], sg=orsig)]), "01 §7.4: k = 2 of count = 3 keys, ascending")
    case("oracle-set-ok-last-three", raw_body(txs=[osraw(2, keys[2:5], sg=orsig)]), "01 §7.4: any three keys, k = 2")
    for label, k, ks in (("count-4", 2, keys[:4]), ("count-5", 2, keys[:5]), ("count-2", 2, keys[:2]), ("count-1", 2, keys[:1]),
                         ("count-0", 2, []), ("count-0-k-1", 1, []), ("count-5-k-1", 1, keys[:5]),
                         ("k-0", 0, keys[:3]), ("k-1", 1, keys[:3]), ("k-3", 3, keys[:3]), ("k-4", 4, keys[:3]), ("k-255", 255, keys[:3]),
                         ("k-1-count-1", 1, keys[:1]), ("k-2-count-2", 2, keys[:2]), ("k-3-count-4", 3, keys[:4]), ("k-3-count-2", 3, keys[:2])):
        case("oracle-set-" + label, raw_body(txs=[osraw(k, ks, sg=orsig)]),
             "01 §7.4, 01 §8 rule 7: an oracle set has k = 2 and count = 3; anything else frames and is not canonical")
    case("oracle-set-keys-descending", raw_body(txs=[osraw(2, [keys[1], keys[0], keys[2]], sg=orsig)]), "01 §8 rule 6: keys ascend as byte strings")
    case("oracle-set-keys-equal", raw_body(txs=[osraw(2, [keys[0], keys[0], keys[1]], sg=orsig)]), "01 §8 rule 6")
    case("oracle-set-keys-last-two-equal", raw_body(txs=[osraw(2, [keys[0], keys[1], keys[1]], sg=orsig)]), "01 §8 rule 6")
    hi, lo, top = b"\x80" + bytes(1311), b"\x7f" + b"\xff" * 1311, b"\x81" + bytes(1311)
    case("oracle-set-keys-unsigned-order-ok", raw_body(txs=[osraw(2, [lo, hi, top], sg=orsig)]), "01 §8 rule 6: 0x7f.. before 0x80.. is ascending")
    case("oracle-set-keys-signed-order", raw_body(txs=[osraw(2, [hi, lo, top], sg=orsig)]), "01 §8 rule 6: 0x80.. is above 0x7f..")
    late_a, late_b, late_c = bytes(1311) + b"\x01", bytes(1311) + b"\x02", bytes(1311) + b"\x03"
    case("oracle-set-keys-late-byte-ok", raw_body(txs=[osraw(2, [late_a, late_b, late_c], sg=orsig)]), "01 §8 rule 6: keys that differ in the last byte")
    case("oracle-set-keys-late-byte-wrong", raw_body(txs=[osraw(2, [late_a, late_c, late_b], sg=orsig)]), "01 §8 rule 6")
    # sizes of the text on the real parameters
    big = nets["goosecoin-3-test"].p
    case("sizes-send-2509", raw_body(txs=[codec.Send(addr(1), addr(2), 5, 10_000, 1, None, sig()).encode()]),
         "01 §7.1: a send without a key is 2,509 bytes", nt="goosecoin-3-test")
    case("sizes-send-3821", raw_body(txs=[send0]), "01 §7.1: a send with a key is 3,821 bytes", nt="goosecoin-3-test")
    case("sizes-oracle-6367", raw_body(txs=[osraw(2, keys[:3])]), "01 §7.4: an oracle set with three keys is 6,367 bytes", nt="goosecoin-3-test")
    case("sizes-snapshot-60", raw_body(sci=raw_sci(1, [snap()])), "08 §3.2: the smallest snapshot is 60 bytes", nt="goosecoin-3-test")
    case("version-2-body", raw_body(), "01 §9: a header version that says nothing keeps the layouts of version 1", version=2)
    return items


# ---------------------------------------------------------------- 08 §10

def records_vectors(o, rng, nets):
    path = "prim/records.jsonl"
    net = "short"
    P = nets[net].p
    k1, k2, k3 = (N.secret_key(i) for i in (2, 3, 4))
    a1, a2, a3 = (address_of(k[0]) for k in (k1, k2, k3))
    for label, old in (("without-agreement", None), ("with-agreement", k2)):
        r = records.sign_request(P, 7, a1, 99, k1[0], k1[1], old)
        raw = r.encode()
        o.vec(path, f"request/good-{label}", "request", {"net": net, "bytes": hx(raw), "current_addr": hx(a2)},
              "08 §10.1: a request " + label + ", 3,779 bytes or 7,511 with the agreement")
        if old:
            o.vec(path, "request/agreement-for-another-current-address", "request",
                  {"net": net, "bytes": hx(raw), "current_addr": hx(a3)},
                  "08 §10.1: the agreement counts only if A(old_pk) is the address the user pays now")
    r = records.sign_request(P, 7, a1, 99, k1[0], k1[1], k2)
    raw = bytearray(r.encode())

    def req(vid, data, note, cur=a2):
        o.vec(path, "request/" + vid, "request", {"net": net, "bytes": hx(bytes(data)), "current_addr": hx(cur)}, note)
    r3 = records.sign_request(P, 7, a3, 99, k1[0], k1[1])
    req("signed-by-one-wallet-for-the-address-of-another", r3.encode(),
        "08 §10.1: sig is a valid CTX_BIND signature of the key pk over the core, but A(pk) is not the addr in the core", cur=a3)
    req("signed-by-the-wallet-of-the-address", records.sign_request(P, 7, a1, 99, k1[0], k1[1]).encode(),
        "08 §10.1: the same, with the address of the key (control)", cur=a3)
    kp = records.sign_keep(P, 7, a3, 99, k1[0], k1[1])
    o.vec(path, "keep/signed-by-one-wallet-for-the-address-of-another", "keep", {"net": net, "bytes": hx(kp.encode())},
          "08 §10.2: a valid signature of the key pk, whose address is not the addr in the core")
    req("wrong-sig", raw[:60] + bytes([raw[60] ^ 1]) + raw[61:], "08 §10.1: a flipped bit in sig (CTX_BIND)")
    req("wrong-old-sig", raw[:-5] + bytes([raw[-5] ^ 1]) + raw[-4:], "08 §10.1: a flipped bit in old_sig (CTX_AGREE)")
    req("addr-is-not-a-of-pk", raw[:6] + bytes([raw[6] ^ 1]) + raw[7:], "08 §10.1: A(pk) must equal addr")
    req("made-changed", raw[:38] + b"\x64" + raw[39:], "08 §10.1: any change of core breaks both signatures")
    req("ver-2", b"\x02" + raw[1:], "08 §10: ver must be 1")
    req("project-2", raw[:1] + b"\x02" + raw[2:], "08 §10: project must be 1")
    req("user-id-0", raw[:2] + bytes(4) + raw[6:], "08 §10: user_id at least 1")
    req("agreed-2", raw[:3778] + b"\x02" + raw[3779:], "08 §10: agreed is 0 or 1")
    req("agreed-0-but-long", raw[:3778] + b"\x00" + raw[3779:], "08 §10: the length must fit the value of agreed")
    req("agreed-1-but-short", raw[:3778] + b"\x01" + b"", "08 §10: the length must fit the value of agreed")
    req("length-3778", raw[:3778], "08 §10.1: lengths other than 3,779 and 7,511")
    req("length-7512", raw + b"\x00", "08 §10.1")
    req("addr-reserved", raw[:6] + POOL + raw[38:], "08 §10.1: addr is not reserved")
    req("addr-burn", raw[:6] + BURN + raw[38:], "08 §10.1: addr is not reserved")
    req("empty", b"", "08 §10.1: no bytes")
    req("signed-by-the-wrong-key-for-the-address", records.sign_request(P, 7, a1, 99, k1[0], k2[1]).encode(),
        "08 §10.1: a signature of another key")
    other = records.sign_request(nets["short-unsorted-oracles"].p, 7, a1, 99, k1[0], k1[1])
    req("signed-for-another-network", other.encode(), "08 §10.1: CHAIN_ID is part of the signed message")
    kp = records.sign_keep(P, 7, a2, 123, k2[0], k2[1])
    kraw = bytearray(kp.encode())

    def keep(vid, data, note):
        o.vec(path, "keep/" + vid, "keep", {"net": net, "bytes": hx(bytes(data))}, note)
    keep("good", kraw, "08 §10.2: a keep record, 3,778 bytes, signed under CTX_KEEP")
    keep("wrong-sig", kraw[:100] + bytes([kraw[100] ^ 1]) + kraw[101:], "08 §10.2: a flipped bit in sig")
    keep("addr-is-not-a-of-pk", kraw[:6] + bytes([kraw[6] ^ 1]) + kraw[7:], "08 §10.2: A(pk) must equal addr")
    keep("signed-under-bind", records.Keep(7, a2, 123, k2[0], __import__("goose3.crypto", fromlist=["x"]).sign(
        k2[1], P.CHAIN_ID + kp.core, P.CTX_BIND)).encode(), "08 §10.2: the context is CTX_KEEP")
    keep("ver-2", b"\x02" + kraw[1:], "08 §10.2: ver must be 1")
    keep("project-0", kraw[:1] + b"\x00" + kraw[2:], "08 §10.2: project must be 1")
    keep("user-id-0", kraw[:2] + bytes(4) + kraw[6:], "08 §10.2: user_id at least 1")
    keep("length-3777", kraw[:-1], "08 §10.2: 3,778 bytes")
    keep("length-3779", kraw + b"\x00", "08 §10.2")
    keep("addr-reserved-is-layout-ok", kraw[:6] + POOL + kraw[38:], "08 §10.2: the table gives no rule on addr beyond A(pk) == addr")
    keep("made-changed", kraw[:38] + b"\x7c" + kraw[39:], "08 §10.2: core changed")


# ---------------------------------------------------------------- 04 §2, §4

def targets(o, rng, nets):
    path = "prim/target.jsonl"
    for i, t in enumerate((1, 2, 3, MAX >> 4, MAX >> 8, MAX, MAX - 1, (1 << 255), (1 << 255) - 1, (1 << 128), 1 << 200)):
        o.vec(path, f"work/{i}-{t.bit_length()}-bits", "work", {"target": target_hex(t)},
              "04 §4: work(block) = 2^256 // (target + 1), at least 1")
    p = params_for_test()
    for nm, t in (("start-target", p.START_TARGET), ("pow-limit", p.POW_LIMIT)):
        o.vec(path, "work/" + nm, "work", {"target": target_hex(t)}, "04 §4: work of the " + nm + " of goosecoin-3-test")
    # next_target: two networks
    for netname in ("short", "goosecoin-3-test"):
        P = nets[netname].p
        g, W, BT = P.GENESIS_HEIGHT, P.RETARGET_WINDOW, P.BLOCK_TIME
        lim, start = P.POW_LIMIT, P.START_TARGET

        def nt(vid, times, targets_, note, h=None, net=netname):
            h = h if h is not None else g + 1 + len(times)
            blocks = [[n(g + 1 + i), n(times[i]), target_hex(targets_[i])] for i in range(len(times))]
            o.vec(path, f"next_target/{net}/{vid}", "next_target", {"net": net, "height": n(h), "blocks": blocks}, note)
        t0 = P.GENESIS_TIME
        for r in (1, 2, 3, 4, W, W + 1, W + 2, 2 * W):
            k = r - 1
            nt(f"r-{r}-on-time", [t0 + BT * (i + 1) for i in range(k)], [start] * k, "04 §2: r = h - GENESIS_HEIGHT; r <= 2 gives START_TARGET, then the growing window")
        # clamps
        for nm, spacing in (("exactly-half", BT // 2), ("one-below-half", BT // 2 - 1), ("one-above-half", BT // 2 + 1),
                            ("exactly-double", BT * 2), ("one-below-double", BT * 2 - 1), ("one-above-double", BT * 2 + 1),
                            ("one-second-apart", 1), ("far-apart", BT * 100), ("on-time", BT)):
            k = W + 1
            mid = start // 2
            nt("window-" + nm, [t0 + spacing * (i + 1) for i in range(k)], [mid] * k,
               "04 §2: the span of the last window is clamped to [want/2, want*2]: spacing " + nm)
        k = W + 1
        nt("cap-at-pow-limit", [t0 + BT * 5 * (i + 1) for i in range(k)], [lim] * k, "04 §2: the result never exceeds POW_LIMIT")
        nt("floor-at-1", [t0 + BT // 2 * (i + 1) for i in range(k)], [1] * k, "04 §2: the result is at least 1")
        nt("floor-at-1-slow", [t0 + BT * 2 * (i + 1) for i in range(k)], [1] * k, "04 §2: slow blocks with target 1 stay 1")
        big = (1 << 256) - 1
        nt("product-over-256-bits", [t0 + BT * 2 * (i + 1) for i in range(k)], [big] * k,
           "04 §2: avg * span needs more than 256 bits; worked out in whole numbers, then capped at POW_LIMIT")
        nt("mixed-targets", [t0 + BT * (i + 1) for i in range(k)], [max(1, lim // (3 + i)) for i in range(k)], "04 §2: the average of the window's targets")
        # alternating times: far apart and one second apart
        times, cur = [], t0
        for i in range(k + 5):
            cur += BT * 50 if i % 2 == 0 else 1
            times.append(cur)
        tg = [start // 3] * len(times)
        nt("times-alternate-far-and-one-second", times, tg, "04 §2: block times alternate between far apart and one second apart", h=g + 1 + len(times))
        # every time is parent time + 1
        times = [t0 + i + 1 for i in range(k + 5)]
        nt("every-time-parent-plus-one", times, tg, "04 §2: every block's time is its parent's time plus 1 (the span clamps at half the window time)",
           h=g + 1 + len(times))
        # a long run whose targets vary: the window slides
        tg2 = [max(1, start // (2 + (i % 5))) for i in range(3 * W)]
        tm2 = [t0 + BT * (i + 1) + (7 * i) % 40 for i in range(3 * W)]
        nt("slides", tm2, tg2, "04 §2: the window slides over the last RETARGET_WINDOW blocks", h=g + 1 + len(tm2))


    # 04 §2 (issue 29): ASERT after the anchor block, on goosecoin-main-rehearsal (ASERT_HALF_LIFE 3,600). The rule
    # reads only the anchor block and the parent, so a vector gives just those two (the average rule gives its window).
    P = nets["main-rehearsal"].p
    g, W, BT, HL, A = P.GENESIS_HEIGHT, P.RETARGET_WINDOW, P.BLOCK_TIME, P.ASERT_HALF_LIFE, P.ASERT_ANCHOR
    lim, start = P.POW_LIMIT, P.START_TARGET
    a, t0 = g + A, P.GENESIS_TIME + 10 * BT

    def asert(vid, anchor_target, dt, dh, note, anchor_time=t0):
        h = a + dh + 1
        blocks = [[n(a), n(anchor_time), target_hex(anchor_target)]]
        if dh > 0:
            blocks.append([n(a + dh), n(anchor_time + dt), target_hex(start)])
        o.vec(path, f"next_target/main-rehearsal/asert-{vid}", "next_target",
              {"net": "main-rehearsal", "height": n(h), "blocks": blocks}, "04 §2 (ASERT): " + note)
    # the last block of the average rule, and the first of ASERT
    k = A - 1
    blocks = [[n(g + 1 + i), n(t0 + BT * (i + 1)), target_hex(start // 2)] for i in range(k)]
    o.vec(path, "next_target/main-rehearsal/average-rule-up-to-the-anchor", "next_target",
          {"net": "main-rehearsal", "height": n(g + A), "blocks": blocks[-(W + 1):]},
          "04 §2: the anchor block itself (r = 2 + 4 * RETARGET_WINDOW = 242) still takes the average rule")
    asert("first-after-anchor", start // 2, 0, 0, "the block after the anchor carries the anchor's target")
    mid = start // 2
    for vid, dt, dh in (("on-time", BT * 500, 500), ("one-half-life-slow", BT * 500 + HL, 500),
                        ("one-half-life-fast", BT * 500 - HL, 500), ("two-half-lives-slow", BT * 10 + 2 * HL, 10),
                        ("one-second-apart", 400, 400), ("quarter-half-life-slow", BT * 7 + HL // 4, 7),
                        ("three-quarters-half-life-fast", BT * 900 - 3 * HL // 4, 900),
                        ("one-second-slow", BT * 3 + 1, 3), ("one-second-fast", BT * 3 - 1, 3),
                        ("fraction-rounds-down", BT * 5 + 7777, 5), ("negative-fraction", BT * 1000 - 12345, 1000),
                        ("sixteen-half-lives-slow", BT + 16 * HL, 1), ("seventeen-half-lives-fast", BT * 3000 - 17 * HL, 3000)):
        asert(vid, mid, dt, dh, f"time from the anchor to the parent {dt} s over {dh} blocks")
    asert("cap-at-pow-limit", lim // 3, BT + 3 * HL, 1, "the result never exceeds POW_LIMIT")
    asert("shift-past-256-bits", start, 10 ** 9, 1, "a parent far behind the schedule: 2^x past 2^256, capped at POW_LIMIT")
    asert("floor-at-1", 5, 300_000, 300_000, "a parent far ahead of the schedule: at least 1")
    asert("anchor-target-1-slow", 1, BT + HL, 1, "an anchor target of 1, one half-life slow: 2")
    asert("anchor-at-pow-limit-fast", lim, BT * 100 - HL, 100, "an anchor target at POW_LIMIT, one half-life fast: half of it")
    asert("shift-left-uncapped", 5, BT + 100 * HL, 1, "100 half-lives slow from an anchor target of 5: 5 * 2^100, shifted left")
    asert("shift-255", 1, BT + 255 * HL, 1, "exactly 255 half-lives slow from target 1: 2^255, capped at POW_LIMIT")
    asert("shift-256", 1, BT + 256 * HL, 1, "exactly 256 half-lives slow: past 2^256, POW_LIMIT without the product")
    asert("shift-minus-16", lim, BT * 20000 - 16 * HL, 20000, "16 half-lives fast: the product shifted right by 32")
    asert("product-over-256-bits", lim, BT * 2 + HL // 2, 2, "anchor target times the factor needs more than 256 bits")

# ---------------------------------------------------------------- 04 §1

def pow_vectors(o, rng, nets):
    path = "prim/pow.jsonl"
    P = nets["short"].p
    for i in range(6):
        hdr = codec.Header(1, 10 + i, rng.randbytes(32), 1000 + i, (MAX >> 4).to_bytes(32, "big"), rng.randbytes(32),
                           rng.randbytes(32), rng.randbytes(32), i, rng.randrange(1 << 32)).encode()
        got = ops.SIMPLE["pow"](o.ctx, {"net": "short", "header": hx(hdr), "target": target_hex(MAX)})
        h = bytes.fromhex(got["pow_hash"])
        hv = int.from_bytes(h, "big")
        for nm, tg in (("equal-to-target", hv), ("one-above", hv + 1), ("one-below", hv - 1), ("max", MAX), ("one", 1)):
            if tg < 1 or tg > MAX:
                continue
            o.vec(path, f"pow/short/{i}/{nm}", "pow", {"net": "short", "header": hx(hdr), "target": target_hex(tg)},
                  "04 §1: pow-test hash = H(\"pow-test\", header); it passes when be(hash) <= be(target); target " + nm)
    pow_randomx(o, rng, nets)


def pow_randomx(o, rng, nets):
    path = "prim/pow-randomx.jsonl"
    P = nets["rehearsal"].p
    E = P.EPOCH_BLOCKS
    for i in range(10):
        height = [1, 2, E - 1, E, E + 1, 2 * E - 1, 2 * E, 2 * E + 1, 3 * E, 3 * E - 1][i]
        hdr = codec.Header(1, height, rng.randbytes(32), 1000 + i, (MAX >> 4).to_bytes(32, "big"), rng.randbytes(32),
                           rng.randbytes(32), rng.randbytes(32), i, rng.randrange(1 << 32)).encode()
        got = ops.SIMPLE["pow"](o.ctx, {"net": "rehearsal", "header": hx(hdr), "target": target_hex(MAX), "height": n(height)})
        hv = int.from_bytes(bytes.fromhex(got["pow_hash"]), "big")
        for nm, tg in (("equal-to-target", hv), ("one-below", hv - 1)):
            if tg < 1:
                continue
            o.vec(path, f"pow-randomx/{i}/{nm}", "pow",
                  {"net": "rehearsal", "header": hx(hdr), "target": target_hex(tg), "height": n(height)},
                  f"04 §1: RandomX v1.2.1 light mode, key = H(\"randomx-key\", u64(height // EPOCH_BLOCKS)), height {height}")
    # Mainnet RandomX work vectors (NET_ID goosecoin-main, issue 30 point 4) with a dedicated RNG stream so the
    # rehearsal vectors above keep their exact bytes.
    mrng = random.Random(20261207)
    M = nets["goosecoin-main"].p
    EM = M.EPOCH_BLOCKS
    for i, height in enumerate((1, EM - 1, EM, EM + 1, 2 * EM)):
        hdr = codec.Header(1, height, mrng.randbytes(32), M.GENESIS_TIME + height * M.BLOCK_TIME,
                           (MAX >> 4).to_bytes(32, "big"), mrng.randbytes(32), mrng.randbytes(32),
                           mrng.randbytes(32), i, mrng.randrange(1 << 32)).encode()
        got = ops.SIMPLE["pow"](o.ctx, {"net": "goosecoin-main", "header": hx(hdr), "target": target_hex(MAX), "height": n(height)})
        hv = int.from_bytes(bytes.fromhex(got["pow_hash"]), "big")
        for nm, tg in (("equal-to-target", hv), ("one-below", hv - 1)):
            if tg < 1:
                continue
            o.vec(path, f"pow-randomx/goosecoin-main/{i}/{nm}", "pow",
                  {"net": "goosecoin-main", "header": hx(hdr), "target": target_hex(tg), "height": n(height)},
                  f"04 §1: RandomX v1.2.1 light mode under NET_ID goosecoin-main, key = H(\"randomx-key\", u64(height // EPOCH_BLOCKS)), height {height}")


# ---------------------------------------------------------------- 06

def nets_vectors(o, nets):
    for name in sorted(nets):
        o.vec("prim/nets.jsonl", "net/" + name, "net", {"net": name}, "06 §2, §3: the parameter hash, the root of the first state, the first block and CHAIN_ID of this network")
    for a, b_ in (("short", "short-versions"), ("short", "short-versions-three"), ("short-versions", "short-versions-three"),
                  ("short", "short-unsorted-oracles"), ("short", "late-start"),
                  ("short", "short-no-dev-share")):
        o.vec("prim/nets.jsonl", f"net_same_id/{a}/{b_}", "net_same_id", {"a": a, "b": b_},
              "06 §1, §3: two variants have the same CHAIN_ID when only VERSION_SCHEDULE differs (no hash covers it); any other "
              "difference changes it (DEV_SHARE 0 is hashed, 1 is not)")
    # a first state of a rehearsal network that is not the starting science state (05 §6 item 6)
    import copy
    rb = nets["rehearsal"]
    rp = rb.p
    from goose3.state import State as _S
    from goose3.statefile import write_state as _w
    base_state = rp.genesis_state()
    variants = {
        "users": _S.from_accounts({}, sci=N.SciState((rp.ORACLE_K, rp.ORACLE_KEYS), None, 0, [N.mkuser(1, bytes([9]) * 32)])),
        "last-export": _S.from_accounts({}, sci=N.SciState((rp.ORACLE_K, rp.ORACLE_KEYS), None, 5, [])),
        "waiting-set": _S.from_accounts({}, sci=N.SciState((rp.ORACLE_K, rp.ORACLE_KEYS), (2, rp.ORACLE_KEYS, 7), 0, [])),
        "admin-nonce": _S.from_accounts({}, admin_nonce=1, sci=base_state.sci),
        "other-oracles": _S.from_accounts({}, sci=N.SciState((2, tuple(pk for pk, _ in N.oracle_pairs([7, 8, 9]))), None, 0, [])),
    }
    for nm in sorted(variants):
        obj = copy.deepcopy(rb.obj)
        del obj["out"]
        obj["first_state"] = hx(_w(rp, variants[nm], 0))
        o.vec("prim/net-bad.jsonl", "net_bad/rehearsal-first-state-" + nm, "net_bad", {"net": obj},
              "05 §6 item 6: the first state of a rehearsal network holds the starting science state and an admin_nonce of 0 (" + nm + ")")
    obj = copy.deepcopy(rb.obj)
    del obj["out"]
    o.vec("prim/net-bad.jsonl", "net_bad/rehearsal-control-ok", "net_bad", {"net": obj}, "05 §6 item 6: the starting science state is accepted (control)")
    # constraints: one per constraint of 06 §1, each refused variant with its accepted twin at the edge (the value
    # one before the refused one, or exactly at the limit); the constraint is named in the note
    base = nets["short"].obj
    bp = nets["short"].p
    import copy

    def make(mutate):
        obj = copy.deepcopy(base)
        del obj["out"]
        mutate(obj)
        return obj

    def accepted(mutate):
        return ops.SIMPLE["net_bad"](o.ctx, {"net": make(mutate)})["ok"]

    def bad(vid, mutate, note):
        out = o.vec("prim/net-bad.jsonl", "net_bad/" + vid, "net_bad", {"net": make(mutate)}, note)
        return out["ok"]

    def pair(vid, refused, twin, note, twin_note=None):
        """A refused variant and the variant at the edge, which is accepted."""
        assert bad(vid, refused, note) is False, vid
        assert bad(vid + "-twin", twin, twin_note or (note + "; the twin: the value at the edge, accepted")) is True, vid + "-twin"

    def setp(k, v):
        def f(ob):
            ob["params"][k] = v
        return f

    def edge(k, candidates):
        for c in candidates:
            if accepted(setp(k, n(c))):
                return c
        raise AssertionError(k)
    bad("control-ok", lambda ob: None, "06 §1: the unchanged variant is accepted")
    two64 = n(1 << 64)
    for k in HASHED_U64 + ("POW_ALGO",):
        top = edge(k, [(1 << 64) - 1, 1 << 63, 1 << 56, 1 << 40, (1 << 32) - 1, 1 << 20, 10 ** 6, 100, 65535, 255, 8, 2, 1])
        pair("over-64-bits-" + k, setp(k, two64), setp(k, n(top)), "06 §1: every number fits in 64 bits (" + k + " = 2^64)",
             f"06 §1: {k} = {top}, the largest value for which the other constraints of 06 §1 on {k} hold, is accepted")
    for k in ("HOLD_BLOCKS", "DAY_BLOCKS", "WINDOW_DAYS", "VAULT_DRIP_BLOCKS", "EMISSION_K", "RETARGET_WINDOW",
              "EPOCH_BLOCKS", "MIN_ACCOUNTS", "FLOOR_MILLI", "BLOCK_TIME", "COIN", "MAX_SUPPLY", "SCI_TEAM",
              "ORACLE_DELAY_BLOCKS", "REBIND_BLOCKS", "SNAP_AGE_BLOCKS"):
        low = edge(k, [1, 2881])
        pair("zero-" + k, setp(k, "0"), setp(k, n(low)), "06 §1: " + k + " is at least 1", f"06 §1: {k} = {low} is accepted")
    pair("zero-SPREAD_DAYS", setp("SPREAD_DAYS", "0"), setp("SPREAD_DAYS", "1"), "06 §1: SPREAD_DAYS is 1 to 254 (0 here)",
         "06 §1: SPREAD_DAYS = 1 is accepted")
    pair("spread-days-255", setp("SPREAD_DAYS", "255"), setp("SPREAD_DAYS", "254"), "06 §1: SPREAD_DAYS is 1 to 254 (255 here)",
         "06 §1: SPREAD_DAYS = 254 is accepted")
    pair("max-supply-over-2-56", setp("MAX_SUPPLY", n((1 << 56) + 1)), setp("MAX_SUPPLY", n(1 << 56)), "06 §1: MAX_SUPPLY is at most 2^56",
         "06 §1: MAX_SUPPLY of exactly 2^56 is allowed")
    pair("day-blocks-over-2-20", setp("DAY_BLOCKS", n((1 << 20) + 1)), setp("DAY_BLOCKS", n(1 << 20)), "06 §1: DAY_BLOCKS is at most 2^20",
         "06 §1: DAY_BLOCKS of exactly 2^20 is allowed")
    for k in ("HOLD_BLOCKS", "WINDOW_DAYS", "VAULT_DRIP_BLOCKS", "RETARGET_WINDOW", "EPOCH_BLOCKS",
              "MIN_ACCOUNTS", "BLOCK_TIME", "CAP_MILLI_PER_SEC", "SCI_TEAM", "ORACLE_DELAY_BLOCKS",
              "REBIND_BLOCKS", "SNAP_AGE_BLOCKS"):
        top = edge(k, [(1 << 32) - 1, 1 << 31, 1 << 20, 10 ** 6])
        pair("over-32-bits-" + k, setp(k, n(1 << 32)), setp(k, n(top)), "06 §1: " + k + " fits in 32 bits",
             f"06 §1: {k} = {top}, the largest value that the other constraints of 06 §1 on {k} allow, is accepted")
    wd_top = (1 << 12) - 1
    pair("window-blocks-over-32-bits", lambda ob: ob["params"].update(DAY_BLOCKS=n(1 << 20), WINDOW_DAYS=n(1 << 12)),
         lambda ob: ob["params"].update(DAY_BLOCKS=n(1 << 20), WINDOW_DAYS=n(wd_top)),
         "06 §1: WINDOW_BLOCKS = DAY_BLOCKS * WINDOW_DAYS fits in 32 bits (2^20 * 2^12 = 2^32)",
         "06 §1: 2^20 * (2^12 - 1) fits in 32 bits")
    # CAP_MILLI = CAP_MILLI_PER_SEC * BLOCK_TIME * WINDOW_BLOCKS exactly 2^63 - 1, and one window day more
    lim = (1 << 63) - 1
    fac = []
    q, d = lim, 3
    for d in (7, 7, 73, 127, 337, 92737, 649657):
        fac.append(d)
    assert eval("*".join(map(str, fac))) == lim
    import itertools
    split = None
    for assign in itertools.product(range(3), repeat=len(fac)):
        g = [1, 1, 1]
        for f, a in zip(fac, assign):
            g[a] *= f
        if all(x < (1 << 32) for x in g) and g[2] > 1:
            split = g
            break
    cps, bt, wd = split
    pair("cap-milli-over-2-63", lambda ob: ob["params"].update(CAP_MILLI_PER_SEC=n(cps), BLOCK_TIME=n(bt), DAY_BLOCKS="1", WINDOW_DAYS=n(wd + 1)),
         lambda ob: ob["params"].update(CAP_MILLI_PER_SEC=n(cps), BLOCK_TIME=n(bt), DAY_BLOCKS="1", WINDOW_DAYS=n(wd)),
         "06 §1: CAP_MILLI at most 2^63 - 1 (here " + f"{cps} * {bt} * {wd + 1}" + ", one window day too many)",
         f"06 §1: CAP_MILLI = {cps} * {bt} * {wd} = 2^63 - 1 exactly is accepted")
    pair("start-target-zero", setp("START_TARGET", target_hex(0)), setp("START_TARGET", target_hex(1)), "06 §1: START_TARGET is at least 1",
         "06 §1: START_TARGET 1 is allowed")
    pair("start-above-limit", lambda ob: ob["params"].update(START_TARGET=target_hex((MAX >> 4) + 1), POW_LIMIT=target_hex(MAX >> 4)),
         lambda ob: ob["params"].update(START_TARGET=target_hex(MAX >> 4), POW_LIMIT=target_hex(MAX >> 4)),
         "06 §1: START_TARGET is at most POW_LIMIT (one above)", "06 §1: START_TARGET equal to POW_LIMIT is allowed")
    cap = bp.CAP_MILLI
    pair("floor-above-cap", setp("FLOOR_MILLI", n(cap + 1)), setp("FLOOR_MILLI", n(cap)), "06 §1: FLOOR_MILLI is at most CAP_MILLI (CAP_MILLI + 1)",
         "06 §1: FLOOR_MILLI = CAP_MILLI is allowed")
    pair("new-members-above-split", lambda ob: ob["params"].update(MAX_SPLIT="4", MAX_NEW_MEMBERS="5"),
         lambda ob: ob["params"].update(MAX_SPLIT="4", MAX_NEW_MEMBERS="4"), "06 §1: MAX_NEW_MEMBERS is at most MAX_SPLIT", "06 §1: MAX_NEW_MEMBERS = MAX_SPLIT is allowed")
    for k in ("MAX_SPLIT", "MAX_TXS", "MAX_WEIGHT", "MAX_SNAP_ENTRIES", "MAX_SNAP_CONFIRMS"):
        top = edge(k, [(1 << 32) - 1, 1 << 31, 1 << 20, 10 ** 6])
        pair("over-32-bits-" + k, setp(k, n(1 << 32)), setp(k, n(top)), "06 §1: " + k + " fits in 32 bits",
             f"06 §1: {k} = {top} is accepted")
    pair("oracles-2", setp("MAX_ORACLES", "2"), setp("MAX_ORACLES", "3"), "06 §1: MAX_ORACLES is between 3 and 8", "06 §1: MAX_ORACLES = 3 is allowed")
    pair("oracles-0", setp("MAX_ORACLES", "0"), setp("MAX_ORACLES", "3"), "06 §1: MAX_ORACLES is between 3 and 8", "06 §1: MAX_ORACLES = 3 is allowed")
    pair("oracles-9", setp("MAX_ORACLES", "9"), setp("MAX_ORACLES", "8"), "06 §1: MAX_ORACLES is between 3 and 8", "06 §1: MAX_ORACLES = 8 is allowed")

    # 06 §1, 03 §5 item 14: the oracle set of a first state, in force or waiting, is 2 of 3 keys
    def first_oracles(oracles, waiting=None):
        def f(ob):
            from goose3.state import State as _St
            st = _St.from_accounts({}, sci=N.SciState(oracles, waiting, 0, []))
            ob["first_state"] = hx(statefile.write_state(bp, st, bp.GENESIS_HEIGHT))
        return f
    pk = lambda *xs: tuple(sorted(N.secret_key(x)[0] for x in xs))      # noqa: E731
    good3 = (2, pk(7, 8, 9))
    for label, ks in (("1-of-1", (1, pk(7))), ("2-of-2", (2, pk(7, 8))), ("3-of-3", (3, pk(7, 8, 9))), ("1-of-3", (1, pk(7, 8, 9))),
                      ("2-of-4", (2, pk(7, 8, 9, 10))), ("1-of-2", (1, pk(7, 8)))):
        pair("first-state-oracles-" + label, first_oracles(ks), first_oracles(good3),
             f"06 §1, 03 §5 item 14: an oracle set of {label} keys is refused; ORACLE_K is 2 and ORACLE_KEYS holds 3 keys",
             "06 §1: a 2-of-3 set of other keys is allowed")
    for label, ks in (("1-of-1", (1, pk(10))), ("3-of-3", (3, pk(10, 11, 2))), ("2-of-4", (2, pk(10, 11, 2, 3)))):
        pair("first-state-waiting-oracles-" + label, first_oracles(good3, ks + (5,)), first_oracles(good3, (2, pk(10, 11, 2), 5)),
             f"03 §5 item 14: a waiting oracle set of {label} keys is refused", "03 §5 item 14: a waiting 2-of-3 set is allowed")
    pair("pow-algo-3", setp("POW_ALGO", "3"), setp("POW_ALGO", "1"), "06 §1: POW_ALGO is 1 or 2", "06 §1: POW_ALGO = 1 is allowed")
    pair("pow-algo-0", setp("POW_ALGO", "0"), setp("POW_ALGO", "2"), "06 §1: POW_ALGO is 1 or 2", "06 §1: POW_ALGO = 2 is allowed")

    def other_net(**repl):
        """A net object whose first state is written again for Params replaced by `repl` (a twin that changes
        NET_ID or GENESIS_HEIGHT must carry a first state of its own)."""
        p2 = bp.replace(**repl)
        h = p2.GENESIS_HEIGHT
        fs = statefile.write_state(p2, N.first_state(p2, N.oracle_set("public3"), {}, (), h), h)
        ob = fmt.net_object("twin", p2, fs, "")
        del ob["out"]
        return lambda _o: _o.clear() or _o.update(ob)
    maxkind = max(len(k) for k in KINDS)
    pair("net-id-empty", lambda ob: ob.update(net_id=""), other_net(NET_ID="a"), "06 §1: NET_ID is not empty", "06 §1: NET_ID of one byte is allowed")
    pair("net-id-blank", lambda ob: ob.update(net_id="a b"), other_net(NET_ID="a~b"), "06 §1: NET_ID bytes are 0x21 to 0x7E (0x20 here)",
         "06 §1: NET_ID with the byte 0x7E is allowed")
    pair("net-id-below-0x21", lambda ob: ob.update(net_id="a\x1fb"), other_net(NET_ID="a!b"), "06 §1: NET_ID bytes are 0x21 to 0x7E (0x1F here)",
         "06 §1: NET_ID with the byte 0x21 is allowed")
    pair("net-id-tag-too-long", lambda ob: ob.update(net_id="n" * (255 - maxkind)), other_net(NET_ID="n" * (254 - maxkind)),
         "06 §1: every hash tag is shorter than 256 bytes (NET_ID of " + str(255 - maxkind) + " bytes, the longest kind has " + str(maxkind) + ")",
         "06 §1: NET_ID of " + str(254 - maxkind) + " bytes: the longest tag has 255 bytes")
    pair("admin-pk-short", setp("ADMIN_PK", hx(bytes(1311))), setp("ADMIN_PK", hx(bytes(1312))), "06 §1: ADMIN_PK is 1,312 bytes", "06 §1: 1,312 bytes")
    pair("dev-addr-short", setp("DEV_ADDR", hx(bytes([9]) * 31)), setp("DEV_ADDR", hx(bytes([9]) * 32)), "06 §1: DEV_ADDR is 32 bytes (31 here)", "06 §1: 32 bytes")
    pair("dev-addr-reserved", setp("DEV_ADDR", hx(bytes(31) + b"\x03")), setp("DEV_ADDR", hx(bytes(30) + b"\x01\x00")),
         "06 §1: DEV_ADDR is not a reserved address (31 zero bytes, then 0x03)", "06 §1: an address with 30 zero bytes first is not reserved")
    pair("schedule-not-at-genesis", lambda ob: ob.update(version_schedule=[["5", "1"]]), lambda ob: ob.update(version_schedule=[["0", "1"]]),
         "06 §1: VERSION_SCHEDULE starts at GENESIS_HEIGHT", "06 §1: starting at GENESIS_HEIGHT")
    pair("schedule-empty", lambda ob: ob.update(version_schedule=[]), lambda ob: ob.update(version_schedule=[["0", "1"]]),
         "06 §1: VERSION_SCHEDULE has at least one pair", "06 §1: one pair")
    pair("schedule-not-ascending-height", lambda ob: ob.update(version_schedule=[["0", "1"], ["0", "2"]]),
         lambda ob: ob.update(version_schedule=[["0", "1"], ["1", "2"]]), "06 §1: VERSION_SCHEDULE heights strictly ascend (equal here)", "06 §1: heights 0 and 1")
    pair("schedule-not-ascending-version", lambda ob: ob.update(version_schedule=[["0", "1"], ["5", "1"]]),
         lambda ob: ob.update(version_schedule=[["0", "1"], ["5", "2"]]), "06 §1: VERSION_SCHEDULE versions strictly ascend (equal here)", "06 §1: versions 1 and 2")
    pair("schedule-version-over-16-bits", lambda ob: ob.update(version_schedule=[["0", "1"], ["5", n(1 << 16)]]),
         lambda ob: ob.update(version_schedule=[["0", "1"], ["5", n((1 << 16) - 1)]]), "06 §1: a version fits in 16 bits (65,536)", "06 §1: version 65,535")
    pair("epoch-not-above-reorg-limit", setp("EPOCH_BLOCKS", "2880"), setp("EPOCH_BLOCKS", "2881"), "06 §1: REORG_LIMIT (2,880) is less than EPOCH_BLOCKS",
         "06 §1: EPOCH_BLOCKS = 2,881")
    g32 = (1 << 32) - 1
    pair("genesis-height-over-32-bits", lambda ob: ob.update(genesis_height=n(1 << 32), version_schedule=[[n(1 << 32), "1"]]),
         other_net(GENESIS_HEIGHT=g32, VERSION_SCHEDULE=((g32, 1),)), "06 §1: GENESIS_HEIGHT fits in 32 bits (2^32)",
         "06 §1: GENESIS_HEIGHT = 2^32 - 1 with a first state of that height")
    bad("first-state-bad-bytes", lambda ob: ob.update(first_state="00" * 50), "05 §6: the first state file is refused")
    pair("first-state-wrong-height", lambda ob: ob.update(genesis_height="1", version_schedule=[["1", "1"]]),
         other_net(GENESIS_HEIGHT=1, VERSION_SCHEDULE=((1, 1),)), "05 §6 item 6: the first state's height is GENESIS_HEIGHT (0 against 1)",
         "05 §6 item 6: GENESIS_HEIGHT 1 with a first state of height 1")
    # 06 §1: DEV_SHARE is 0 or 1, written only when it is not 1; the goosecoin-3 networks keep the dev share (1),
    # the main networks have none (0), a variant of goosecoin-3-test may have either
    pair("dev-share-2", setp("DEV_SHARE", "2"), setp("DEV_SHARE", "0"), "06 §1: DEV_SHARE is 0 or 1 (2 here)",
         "06 §1: DEV_SHARE 0 is allowed on a variant of goosecoin-3-test")
    assert bad("dev-share-1-written", setp("DEV_SHARE", "1"),
               "06 §1: DEV_SHARE 1 written out is the same as left out, and is accepted") is True

    def on_net(name, vid, value, note, want):
        obj = copy.deepcopy(nets[name].obj)
        del obj["out"]
        if value is None:
            obj["params"].pop("DEV_SHARE", None)
        else:
            obj["params"]["DEV_SHARE"] = value
        assert o.vec("prim/net-bad.jsonl", "net_bad/" + vid, "net_bad", {"net": obj}, note)["ok"] is want, vid
    on_net("rehearsal", "rehearsal-dev-share-0", "0", "06 §1: goosecoin-3-rehearsal has DEV_SHARE 1 (0 here)", False)
    on_net("rehearsal", "rehearsal-dev-share-0-twin", "1", "06 §1: goosecoin-3-rehearsal has DEV_SHARE 1 (written out, accepted)", True)
    on_net("main-rehearsal", "main-rehearsal-dev-share-1", "1", "06 §1: goosecoin-main-rehearsal has DEV_SHARE 0 (1 here)", False)
    on_net("main-rehearsal", "main-rehearsal-dev-share-absent", None,
           "06 §1: goosecoin-main-rehearsal has DEV_SHARE 0 (left out, so 1)", False)
    on_net("main-rehearsal", "main-rehearsal-dev-share-absent-twin", "0",
           "06 §1: goosecoin-main-rehearsal has DEV_SHARE 0 (written out, accepted)", True)
    on_net("main-rehearsal", "main-rehearsal-dev-share-1-twin", "0", "06 §1: goosecoin-main-rehearsal has DEV_SHARE 0 (accepted)", True)
    # 04 §2, 06 §1 (issue 29): ASERT_HALF_LIFE is 0 or from BLOCK_TIME to 2^32; 0 on goosecoin-3-rehearsal, 3,600 on
    # goosecoin-main-rehearsal; written only when it is not 0
    pair("asert-half-life-below-block-time", setp("ASERT_HALF_LIFE", "29"), setp("ASERT_HALF_LIFE", "30"),
         "06 §1: ASERT_HALF_LIFE is 0 or at least BLOCK_TIME (29 here)", "06 §1: ASERT_HALF_LIFE = BLOCK_TIME on a variant of goosecoin-3-test")
    pair("asert-half-life-over-2-32", setp("ASERT_HALF_LIFE", n((1 << 32) + 1)), setp("ASERT_HALF_LIFE", n(1 << 32)),
         "06 §1: ASERT_HALF_LIFE is at most 2^32 (2^32 + 1 here)", "06 §1: ASERT_HALF_LIFE = 2^32")

    def on_net_asert(name, vid, value, note, want):
        obj = copy.deepcopy(nets[name].obj)
        del obj["out"]
        if value is None:
            obj["params"].pop("ASERT_HALF_LIFE", None)
        else:
            obj["params"]["ASERT_HALF_LIFE"] = value
        assert o.vec("prim/net-bad.jsonl", "net_bad/" + vid, "net_bad", {"net": obj}, note)["ok"] is want, vid
    on_net_asert("rehearsal", "rehearsal-asert-3600", "3600", "06 §1: goosecoin-3-rehearsal has ASERT_HALF_LIFE 0 (3,600 here)", False)
    on_net_asert("main-rehearsal", "main-rehearsal-asert-absent", None,
                 "06 §1: goosecoin-main-rehearsal has ASERT_HALF_LIFE 3,600 (left out, so 0)", False)
    on_net_asert("main-rehearsal", "main-rehearsal-asert-3601", "3601", "06 §1: goosecoin-main-rehearsal has ASERT_HALF_LIFE 3,600 (3,601 here)", False)
    on_net_asert("rehearsal", "rehearsal-asert-3600-twin", None, "06 §1: goosecoin-3-rehearsal has ASERT_HALF_LIFE 0 (left out, accepted)", True)
    on_net_asert("main-rehearsal", "main-rehearsal-asert-absent-twin", "3600", "06 §1: goosecoin-main-rehearsal has ASERT_HALF_LIFE 3,600 (accepted)", True)
    on_net_asert("main-rehearsal", "main-rehearsal-asert-3601-twin", "3600", "06 §1: goosecoin-main-rehearsal has ASERT_HALF_LIFE 3,600 (accepted)", True)


# ---------------------------------------------------------------- 05 §6

def state_files(o, rng, nets):
    from .sfcases import generate
    generate(o, rng, nets)


# ---------------------------------------------------------------- 05 §3, 08 §7

def leaves(o, rng, nets):
    path = "prim/leaf.jsonl"
    net = "short"
    zero = hx(bytes(32))

    def leaf(vid, note, addr=None, balance=0, nonce=0, vesting=(), held=(), presence=()):
        inp = {"net": net, "addr": hx(addr or rng.randbytes(32)), "balance": n(balance), "nonce": n(nonce),
               "vesting": [[n(a), n(b)] for a, b in vesting],
               "held": [[n(a), n(b)] for a, b in held],
               "presence": [n(x) for x in presence]}
        o.vec(path, "leaf/" + vid, "leaf", inp, note)
    leaf("balance-only", "05 §3: an account with a balance and nothing else; held_hash is 32 zero bytes", balance=5)
    leaf("max-values", "05 §3: u64 maximum values", balance=2**64 - 1, nonce=2**64 - 1, vesting=[(2**64 - 1, 2**64 - 1)],
         held=[(2**64 - 1, 2**64 - 1)], presence=[2**64 - 1])
    leaf("nonce", "05 §3: the nonce is the second u64", balance=3, nonce=9)
    leaf("vesting-three", "05 §3: vesting is a u32 count and (orig, left) pairs in stored order", balance=1,
         vesting=[(100, 50), (7, 7), (1000, 1)])
    leaf("presence-four", "05 §3: presence is a u32 count and u64 heights", balance=1, presence=[1, 5, 6, 200])
    leaf("held-one", "05 §3: held_hash = H(\"held\", u32 count || (gross, release) pairs)", balance=1, held=[(1000, 77)])
    leaf("held-three", "05 §3: held_hash over three tranches, hashed as given", balance=1, held=[(1000, 77), (5, 77), (9, 100)])
    leaf("everything", "05 §3: every field in use", balance=12345, nonce=3, vesting=[(9, 4)], held=[(50, 10), (60, 20)],
         presence=[8, 9])
    for i in range(6):
        leaf(f"random-{i}", "05 §3: a random account", balance=rng.randrange(1 << 40), nonce=rng.randrange(3),
             vesting=[(rng.randrange(1, 1000), rng.randrange(1, 1000)) for _ in range(rng.randrange(3))],
             held=sorted((rng.randrange(1, 1000), rng.randrange(1000)) for _ in range(rng.randrange(4))),
             presence=sorted(set(rng.randrange(1000) for _ in range(rng.randrange(5)))))
    # science users
    p2 = "prim/user.jsonl"

    def user(vid, note, uid=1, addr=None, since=0, move_to=bytes(32), move_at=0, milli=0, team=0, at=0, elig=0, booked=()):
        u = {"user_id": n(uid), "addr": hx(addr or rng.randbytes(32)), "since": n(since), "move_to": hx(move_to),
             "move_at": n(move_at), "milli": n(milli), "team": n(team), "at": n(at), "elig": n(elig),
             "booked": [[n(a), n(b)] for a, b in booked]}
        o.vec(p2, "user_hash/" + vid, "user_hash", {"net": net, "user": u}, note)
    user("no-bookings", "08 §7: user_hash over a user with no bookings (a file or state with one is refused by 03 §5 item 10, but it hashes)")
    user("one-booking", "08 §7: one booking", booked=[(5, 10)], elig=10)
    user("many-bookings", "08 §7: five bookings", booked=[(1, 1), (2, 3), (50, 99), (51, 100), (2**40, 2**41)], elig=2**41)
    user("waiting-move", "08 §7: a waiting move", move_to=rng.randbytes(32), move_at=2**33, since=7, booked=[(7, 0)])
    user("max-fields", "08 §7: maximum values", uid=2**32 - 1, since=2**64 - 1, move_at=2**64 - 1, milli=2**63 - 1,
         team=2**32 - 1, at=2**64 - 1, elig=2**64 - 1, booked=[(2**64 - 1, 2**64 - 1)])
    user("team-79", "08 §7: team 79 and a total", milli=123456789, team=79, at=33, elig=44, booked=[(3, 44)])
    user("uid-256", "08 §7: user_id is u32 little-endian: 256 is 00 01 00 00", uid=256)
    user("uid-65536", "08 §7: user_id 65,536", uid=65536)
