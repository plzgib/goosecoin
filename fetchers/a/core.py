"""Fetcher A: what the oracles compute (08 section 9): the code, the candidates and confirms, the entries,
base_height, and the bytes of core. Pure functions of (state after B, the file, the records)."""
import base64
import hashlib
import re
import struct

from goose3.codec import Snapshot
from goose3.records import agreement_counts
from goose3.state import ZERO32

from . import recs

CODE_RE = re.compile(r"\[goose:[a-z2-7]{16}\]")


def code_of(addr):
    """08 section 9 The code: `goose:` + first 16 chars of lowercase base32 (no padding) of
    SHA3-256("goosecoin|sci-code|" || addr)."""
    d = hashlib.sha3_256(b"goosecoin|sci-code|" + addr).digest()
    return "goose:" + base64.b32encode(d).decode("ascii").lower()[:16]


def shows_code(name, addr):
    """A name shows code(addr) when it holds exactly one match of the pattern and that match is
    `[` + code(addr) + `]`."""
    m = CODE_RE.findall(name)
    return len(m) == 1 and m[0] == "[" + code_of(addr) + "]"


def pick_base(params, tip, newest_flag, knobs):
    """08 section 9 State used: the newest multiple of `base_step` that is at least `base_depth` below the
    tip, not below GENESIS_HEIGHT, not below the newest block holding a snapshot that took effect.
    None if there is none yet."""
    step, depth = knobs["base_step"], knobs["base_depth"]
    c = ((tip - depth) // step) * step
    if c < max(params.GENESIS_HEIGHT, newest_flag):
        return None
    return c


# ---------------------------------------------------------------- choosing the record of a user ID

def choose_records(params, tip, S_B, fdata, records):
    """"The records of the turn" -> the one request and one keep record per user ID that the build uses:
    of those that count, the one that 10.3 would hold. `records` is an iterable of Rec.
    Counts: made <= tip; layout and signatures valid; request: user in the file and name shows
    code(addr); keep: in the state after B the user pays addr."""
    reqs, keeps = {}, {}
    for r in records:
        o = r.obj
        if o.made > tip:
            continue
        if not recs.sigs_ok(params, r):
            continue
        if r.kind == "request":
            f = fdata.users.get(o.user_id)
            if f is None or not shows_code(f[0], o.addr):
                continue
            cur = reqs.get(o.user_id)
            if cur is None or recs.better(r, cur):
                reqs[o.user_id] = r
        else:
            U = S_B.sci.user(o.user_id)
            if U is None or U.addr != o.addr:
                continue
            cur = keeps.get(o.user_id)
            if cur is None or recs.better(r, cur):
                keeps[o.user_id] = r
    return reqs, keeps


# ---------------------------------------------------------------- candidates

class Cand:
    __slots__ = ("uid", "addr", "how", "group", "rec", "move_at")

    def __init__(self, uid, addr, how, group, rec, move_at=0):
        self.uid, self.addr, self.how, self.group, self.rec, self.move_at = uid, addr, how, group, rec, move_at


G_KEEP, G_FIRST, G_MOVE, G_WAIT = 0, 1, 2, 3


def candidates(params, knobs, S, base, fdata, reqs, keeps):
    """08 section 9 Confirms: at most one candidate per user ID."""
    life = knobs["request_life_blocks"]
    out = []
    for uid in sorted(set(reqs) | set(keeps)):
        U = S.sci.user(uid)
        k = keeps.get(uid)
        # 1. Keep
        if U is not None and U.move_to != ZERO32 and k is not None \
                and k.made >= U.move_at - params.REBIND_BLOCKS:
            out.append(Cand(uid, U.addr, 2, G_KEEP, k, U.move_at))
            continue
        # 2. the request
        r = reqs.get(uid)
        if r is None:
            continue
        o = r.obj
        if not (o.made + life >= base and o.addr not in S.sci.by_addr):
            continue
        if U is None:
            out.append(Cand(uid, o.addr, 0, G_FIRST, r))
        elif agreement_counts(o, U.addr):
            if base + 1 - U.since >= params.REBIND_BLOCKS:
                out.append(Cand(uid, o.addr, 1, G_MOVE, r))
        else:
            if U.move_at <= base + 1:
                g = G_MOVE if U.move_to == o.addr else G_WAIT
                out.append(Cand(uid, o.addr, 0, g, r))
    return out


def select_confirms(params, cands, fdata):
    """Per address only the lowest user ID; then, if more than MAX_SNAP_CONFIRMS are left, the places go
    to keeps (lowest move_at first), first links, moves that happen, waits that start; within groups
    first links / moves / waits the highest total in the file first; among equals the lowest user ID."""
    seen = {}
    for c in sorted(cands, key=lambda c: c.uid):
        if c.addr not in seen:
            seen[c.addr] = c
    left = list(seen.values())
    if len(left) > params.MAX_SNAP_CONFIRMS:
        def key(c):
            if c.group == G_KEEP:
                return (0, c.move_at, c.uid)
            return (c.group, -fdata.users[c.uid][2], c.uid)
        left.sort(key=key)
        left = left[:params.MAX_SNAP_CONFIRMS]
    left.sort(key=lambda c: c.uid)
    return left


def make_entries(params, S, fdata, confirmed_new):
    """08 section 9 Entries."""
    q = []                                  # (waited-since, 0 listed / 1 not, uid, entry)
    for uid in S.sci.sorted_ids:
        f = fdata.users.get(uid)
        if f is None:
            continue
        U = S.sci.users[uid]
        if f[2] != U.milli or f[1] != U.team:
            listed = U.at != 0
            q.append((0, U.at if listed else U.since, 0 if listed else 1, uid, (uid, f[2], f[1])))
    new = []
    for uid in confirmed_new:
        f = fdata.users.get(uid)
        if f is not None and (f[2] != 0 or f[1] != 0):
            new.append((1, uid, (uid, f[2], f[1])))
    q.sort(key=lambda x: (x[1], x[2], x[3]))
    allq = [x[4] for x in q] + [x[2] for x in sorted(new)]
    allq = allq[:params.MAX_SNAP_ENTRIES]
    return sorted(allq)


class Built:
    __slots__ = ("core", "snap", "reqs", "keeps", "first_links", "first_links_low")

    def used(self, uids):
        """The request and the keep record this build chose for each of these user IDs: all that its result
        for them depends on."""
        return [d[u] for u in uids for d in (self.reqs, self.keeps) if u in d]


def build(params, knobs, S, base, fdata, tip, records):
    """The snapshot (without signatures) that an oracle builds from the state after B, the file and the
    records of the turn. Returns Built."""
    reqs, keeps = choose_records(params, tip, S, fdata, records)
    cands = candidates(params, knobs, S, base, fdata, reqs, keeps)
    chosen = select_confirms(params, cands, fdata)
    confirms = [(c.uid, c.addr, c.how) for c in chosen]
    new_ids = [c.uid for c in chosen if S.sci.user(c.uid) is None]
    entries = make_entries(params, S, fdata, new_ids)
    sn = Snapshot(fdata.export_time, base, confirms, entries, 0, (), fdata.file_hash)
    b = Built()
    b.snap, b.core = sn, sn.core
    b.reqs, b.keeps = reqs, keeps
    fl = [c for c in cands if c.group == G_FIRST]
    b.first_links = len(fl)
    b.first_links_low = sum(1 for c in fl if fdata.users[c.uid][2] < 1_000_000)
    return b


def parse_core(core):
    """Strictly: (export_time, base_height, file_hash, confirms, entries) or None."""
    try:
        if len(core) < 55 + 4:
            return None
        ver, kind, project, export_time, base, fh, nc = struct.unpack_from("<BBBQQ32sI", core, 0)
        if (ver, kind, project) != (1, 1, 1):
            return None
        pos = 55
        confirms = []
        for _ in range(nc):
            u, a, how = struct.unpack_from("<I32sB", core, pos)
            confirms.append((u, a, how))
            pos += 37
        (ne,) = struct.unpack_from("<I", core, pos)
        pos += 4
        entries = []
        for _ in range(ne):
            u, m, t = struct.unpack_from("<IQI", core, pos)
            entries.append((u, m, t))
            pos += 16
        if pos != len(core):
            return None
        return export_time, base, fh, confirms, entries
    except struct.error:
        return None


def differing_uids(a, b):
    """User IDs for which two builds (parsed cores) differ in their confirm or their entry."""
    ca, cb = {c[0]: c for c in a[3]}, {c[0]: c for c in b[3]}
    ea, eb = {c[0]: c for c in a[4]}, {c[0]: c for c in b[4]}
    out = set()
    for d1, d2 in ((ca, cb), (ea, eb)):
        for u in set(d1) | set(d2):
            if d1.get(u) != d2.get(u):
                out.add(u)
    return sorted(out)
