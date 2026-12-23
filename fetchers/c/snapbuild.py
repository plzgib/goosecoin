"""08 section 9: Confirms, Entries and the snapshot bytes. Pure functions of (state after B, file, records)."""
import struct

from goose3.codec import Snapshot
from goose3.records import agreement_counts
from goose3.state import ZERO32

from .recs import better
from .xmlread import shows_code


class Cand:
    __slots__ = ("uid", "addr", "how", "kind", "rec", "move_at")

    def __init__(self, uid, addr, how, kind, rec, move_at=0):
        self.uid, self.addr, self.how, self.kind, self.rec, self.move_at = uid, addr, how, kind, rec, move_at


GROUP = {"keep": 0, "first": 1, "move": 2, "wait": 3}


def select_records(params, users, SB, tip, recs):
    """The records of the turn that count (08 section 9), and of them for each user ID the request and the keep
    record that 10.3 would hold. `users` is the file's {id: Row}, SB the state after B, `tip` the oracle's tip."""
    reqs, keeps = {}, {}
    for r in recs:
        if r.made > tip:
            continue
        if r.type == "request":
            row = users.get(r.uid)
            if row is None or not shows_code(row.name, r.addr):
                continue
            if not r.valid(params):
                continue
            cur = reqs.get(r.uid)
            if cur is None or better(r, cur):
                reqs[r.uid] = r
        else:
            U = SB.sci.users.get(r.uid)
            if U is None or U.addr != r.addr:
                continue
            if not r.valid(params):
                continue
            cur = keeps.get(r.uid)
            if cur is None or better(r, cur):
                keeps[r.uid] = r
    return reqs, keeps


def candidates(params, request_life, base, SB, reqs, keeps):
    """One candidate at most for each user ID (08 section 9, Confirms 1 and 2)."""
    S = SB.sci
    out = []
    for u in sorted(set(reqs) | set(keeps)):
        U = S.users.get(u)
        k = keeps.get(u)
        # 1. Keep
        if U is not None and U.move_to != ZERO32 and k is not None and k.made >= U.move_at - params.REBIND_BLOCKS:
            out.append(Cand(u, U.addr, 2, "keep", k, U.move_at))
            continue
        # 2. the request
        r = reqs.get(u)
        if r is None:
            continue
        if not (r.made + request_life >= base):
            continue
        if r.addr in S.by_addr:
            continue
        if U is None:
            out.append(Cand(u, r.addr, 0, "first", r))
        elif agreement_counts(r.obj, U.addr):
            if base + 1 - U.since >= params.REBIND_BLOCKS:
                out.append(Cand(u, r.addr, 1, "move", r))
        else:
            if U.move_at <= base + 1:
                kind = "move" if (U.move_to != ZERO32 and r.addr == U.move_to) else "wait"
                out.append(Cand(u, r.addr, 0, kind, r))
    return out


def order_confirms(params, users, cands):
    """For each address only the candidate with the lowest user ID; then, if more than MAX_SNAP_CONFIRMS
    are left, the places go by group and total (08 section 9). Returns the kept candidates, ascending by user ID."""
    best = {}
    for c in cands:
        cur = best.get(c.addr)
        if cur is None or c.uid < cur.uid:
            best[c.addr] = c
    left = list(best.values())
    if len(left) > params.MAX_SNAP_CONFIRMS:
        def key(c):
            if c.kind == "keep":
                return (0, c.move_at, c.uid)
            return (GROUP[c.kind], -users[c.uid].milli, c.uid)
        left.sort(key=key)
        left = left[:params.MAX_SNAP_CONFIRMS]
    left.sort(key=lambda c: c.uid)
    return left


def build_entries(params, users, SB, confirms):
    """One entry for each user in the state and each user that a confirm creates, that is in the file with a
    total or team different from the state's (0, 0 for new). Too many: the longest waiting first."""
    S = SB.sci
    old = []
    for uid in S.sorted_ids:
        row = users.get(uid)
        if row is None:
            continue
        U = S.users[uid]
        if row.milli != U.milli or row.team != U.team:
            waited = U.at if U.at != 0 else U.since
            old.append((waited, 0 if U.at != 0 else 1, uid))
    old.sort()
    new = sorted({u for (u, a, how) in confirms if u not in S.users})
    new = [u for u in new if u in users and (users[u].milli, users[u].team) != (0, 0)]
    order = [t[2] for t in old] + new
    order = order[:params.MAX_SNAP_ENTRIES]
    order.sort()
    return [(u, users[u].milli, users[u].team) for u in order]


class Build:
    __slots__ = ("core", "confirms", "entries", "cands", "first_links", "behind", "picked")


def build_snapshot(params, request_life, export_time, file_hash, users, base, SB, tip, recs):
    reqs, keeps = select_records(params, users, SB, tip, recs)
    cands = candidates(params, request_life, base, SB, reqs, keeps)
    kept = order_confirms(params, users, cands)
    confirms = [(c.uid, c.addr, c.how) for c in kept]
    entries = build_entries(params, users, SB, confirms)
    sn = Snapshot(export_time, base, confirms, entries, 0, (), file_hash)
    b = Build()
    b.core = sn.core
    b.confirms, b.entries = confirms, entries
    b.cands = cands
    b.first_links = [c for c in cands if c.kind == "first"]
    b.behind = [c.rec for c in kept]
    b.picked = {}                      # user ID -> the records the build looked at for it: one request, one keep record
    for d in (reqs, keeps):
        for uid, rec in d.items():
            b.picked.setdefault(uid, []).append(rec)
    return b


_HEAD = struct.Struct("<BBBQQ32sI")


def parse_core(core):
    """(export_time, base_height, file_hash, confirms, entries) of the bytes of a core, or ValueError."""
    try:
        ver, kind, project, E, base, fh, nc = _HEAD.unpack_from(core, 0)
        pos = _HEAD.size
        confirms = []
        for _ in range(nc):
            confirms.append(struct.unpack_from("<I32sB", core, pos))
            pos += 37
        (ne,) = struct.unpack_from("<I", core, pos)
        pos += 4
        entries = []
        for _ in range(ne):
            entries.append(struct.unpack_from("<IQI", core, pos))
            pos += 16
    except struct.error as e:
        raise ValueError(str(e))
    if pos != len(core):
        raise ValueError("bytes left over")
    return E, base, fh, confirms, entries
