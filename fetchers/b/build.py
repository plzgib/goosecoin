"""08 §9: the records of a build, confirms, entries, and the bytes of a snapshot's core."""
import hashlib
import struct

from goose3 import codec, records
from goose3.state import ZERO32

from . import files

HOW_ASKED, HOW_AGREED, HOW_KEEP = 0, 1, 2


def sha3(b):
    return hashlib.sha3_256(b).digest()


# ------------------------------------------------------------------ records

class Rec:
    """One record: kind "request" or "keep", its bytes and its decoded form."""
    __slots__ = ("kind", "raw", "obj", "h")

    def __init__(self, kind, raw, obj):
        self.kind, self.raw, self.obj, self.h = kind, raw, obj, sha3(raw)


def decode(kind, raw):
    """Layout of 08 §10.1 or §10.2. Returns a Rec; raises records.RecordError (or ValueError)."""
    raw = bytes(raw)
    if kind == "request":
        return Rec(kind, raw, records.decode_request(raw))
    if kind == "keep":
        return Rec(kind, raw, records.decode_keep(raw))
    raise ValueError("unknown record type")


def req_key(r):
    """08 §10.3: the highest made; among equal made, agreed 1 before 0, then the lower bytes. Smaller key wins."""
    return (-r.obj.made, -r.obj.agreed, r.raw)


def keep_key(r):
    """The highest made; among equals the lower bytes."""
    return (-r.obj.made, r.raw)


def key_of(r):
    return req_key(r) if r.kind == "request" else keep_key(r)


class RecSet:
    """The records of a turn: user id -> {hash: Rec}, for requests and for keep records."""

    def __init__(self):
        self.reqs = {}
        self.keeps = {}

    def add(self, rec):
        d = self.reqs if rec.kind == "request" else self.keeps
        d.setdefault(rec.obj.user_id, {})[rec.h] = rec

    def copy(self):
        c = RecSet()
        c.reqs = {u: dict(d) for u, d in self.reqs.items()}
        c.keeps = {u: dict(d) for u, d in self.keeps.items()}
        return c

    def merged(self, other):
        c = self.copy()
        for d in (other.reqs, other.keeps):
            for recs in d.values():
                for r in recs.values():
                    c.add(r)
        return c

    def count(self):
        return sum(len(d) for d in self.reqs.values()) + sum(len(d) for d in self.keeps.values())

    def all(self):
        out = []
        for d in (self.reqs, self.keeps):
            for recs in d.values():
                out.extend(recs.values())
        return out


# ------------------------------------------------------------------ what counts

def request_counts(params, rec, F, tip, verify):
    """08 §9 "The records of a build": a request counts if made is not above the tip, it has the layout and
    the valid signatures of §10.1, and in the file of this export its user is in the file and the name shows
    code(addr)."""
    r = rec.obj
    if r.made > tip:
        return False
    fu = F.get(r.user_id)
    if fu is None or not files.name_shows(fu[0], r.addr):
        return False
    return verify(rec)


def keep_counts(params, rec, S, tip, verify):
    """A keep record counts if made is not above the tip, it has the valid signature, and in the state after
    B its user is a user that pays addr."""
    k = rec.obj
    if k.made > tip:
        return False
    U = S.sci.users.get(k.user_id)
    if U is None or U.addr != k.addr:
        return False
    return verify(rec)


def choose(params, recset, S, F, tip, verify):
    """For each user ID one request and one keep record, of those that count, the one 08 §10.3 would hold.
    Returns (reqs, keeps): user id -> Rec."""
    reqs, keeps = {}, {}
    for uid, d in recset.reqs.items():
        ok = [r for r in d.values() if request_counts(params, r, F, tip, verify)]
        if ok:
            reqs[uid] = min(ok, key=req_key)
    for uid, d in recset.keeps.items():
        ok = [r for r in d.values() if keep_counts(params, r, S, tip, verify)]
        if ok:
            keeps[uid] = min(ok, key=keep_key)
    return reqs, keeps


# ------------------------------------------------------------------ confirms

def candidates(params, S, b, F, reqs, keeps, request_life):
    """The candidate for each user ID: [(user_id, addr, how, Rec)], after the rule of one candidate per
    address (lowest user ID)."""
    sci = S.sci
    cands = {}
    for uid in set(reqs) | set(keeps):
        U = sci.users.get(uid)
        k = keeps.get(uid)
        # 1. Keep
        if k is not None and U is not None and U.move_to != ZERO32 \
                and k.obj.made >= U.move_at - params.REBIND_BLOCKS:
            cands[uid] = (uid, U.addr, HOW_KEEP, k)
            continue
        # 2. the request
        r = reqs.get(uid)
        if r is None:
            continue
        q = r.obj
        if not (q.made + request_life >= b):
            continue
        if sci.by_addr.get(q.addr) is not None:
            continue
        if U is None:
            cands[uid] = (uid, q.addr, HOW_ASKED, r)
        elif q.agreed and records.agreement_counts(q, U.addr):
            if b + 1 - U.since >= params.REBIND_BLOCKS:
                cands[uid] = (uid, q.addr, HOW_AGREED, r)
        else:
            if U.move_at <= b + 1:
                cands[uid] = (uid, q.addr, HOW_ASKED, r)
    by_addr = {}
    for c in cands.values():
        a = c[1]
        if a not in by_addr or c[0] < by_addr[a][0]:
            by_addr[a] = c
    return sorted(by_addr.values())


def order_confirms(params, S, F, cands):
    """If more than MAX_SNAP_CONFIRMS are left: keeps (lowest move_at first), first links, moves that happen,
    waits that start; within the last three the highest total in the file first; among equals the lowest
    user ID."""
    sci = S.sci
    limit = params.MAX_SNAP_CONFIRMS
    if len(cands) <= limit:
        return list(cands)

    def key(c):
        uid, addr, how, _ = c
        U = sci.users.get(uid)
        if how == HOW_KEEP:
            return (0, U.move_at, uid)
        total = F[uid][2] if uid in F else 0
        if U is None:
            g = 1
        elif how == HOW_AGREED or (how == HOW_ASKED and U.move_to == addr):
            g = 2
        else:
            g = 3
        return (g, -total, uid)
    return sorted(cands, key=key)[:limit]


# ------------------------------------------------------------------ entries

def entries_for(params, S, F, confirmed_new):
    """One entry for each user in S, and for each user ID that a confirm makes a user, that is in the file
    with a total or a team different from the state's (0 and 0 for new). Returns [(uid, milli, team)]
    ascending by user ID, cut to MAX_SNAP_ENTRIES in the order of 08 §9 "Entries"."""
    sci = S.sci
    rows = []
    for uid, u in sci.users.items():
        fu = F.get(uid)
        if fu is None:
            continue
        if fu[2] != u.milli or fu[1] != u.team:
            w = u.at if u.at != 0 else u.since
            rows.append(((0, w, 0 if u.at != 0 else 1, uid), uid, fu[2], fu[1]))
    for uid in confirmed_new:
        fu = F.get(uid)
        if fu is None:
            continue
        if fu[2] != 0 or fu[1] != 0:
            rows.append(((1, 0, 0, uid), uid, fu[2], fu[1]))
    rows.sort()
    rows = rows[:params.MAX_SNAP_ENTRIES]
    return sorted((uid, milli, team) for _, uid, milli, team in rows)


# ------------------------------------------------------------------ the snapshot

class Built:
    __slots__ = ("core", "confirms", "entries", "recs", "reqs", "keeps", "first_links", "first_links_low",
                 "moves_waiting")

    def chosen_for(self, uid):
        """The request and the keep record chosen for this user ID. The build depends on no other of its records."""
        return [r for r in (self.reqs.get(uid), self.keeps.get(uid)) if r is not None]


def build_core(params, S, b, F, export_time, fhash, recset, tip, verify, request_life):
    """The core of the snapshot built on the state S after the block at b. Returns Built, with `recs` the
    record behind every confirm."""
    reqs, keeps = choose(params, recset, S, F, tip, verify)
    cands = candidates(params, S, b, F, reqs, keeps, request_life)
    first = [c for c in cands if c[0] not in S.sci.users]
    chosen = order_confirms(params, S, F, cands)
    chosen = sorted(chosen, key=lambda c: c[0])
    confirms = [(u, a, how) for u, a, how, _ in chosen]
    new_ids = [u for u, _, _, _ in chosen if u not in S.sci.users]
    entries = entries_for(params, S, F, new_ids)
    sn = codec.Snapshot(export_time, b, confirms, entries, 0, (), fhash)
    out = Built()
    out.core = sn.core
    out.confirms, out.entries = confirms, entries
    out.recs = [c[3] for c in chosen]
    out.reqs, out.keeps = reqs, keeps
    out.first_links = len(first)
    out.first_links_low = sum(1 for c in first if F[c[0]][2] < 1_000_000)
    out.moves_waiting = sum(1 for u in S.sci.users.values() if u.move_to != ZERO32)
    return out


_HEAD = struct.Struct("<BBBQQ32sI")
_CONF = struct.Struct("<I32sB")
_ENT = struct.Struct("<IQI")


def parse_core(core):
    """(ver, kind, project, export_time, base_height, file_hash, confirms, entries) or None."""
    try:
        ver, kind, proj, et, bh, fh, cc = _HEAD.unpack_from(core, 0)
        pos = _HEAD.size
        if cc * _CONF.size > len(core) - pos:
            return None
        confirms = []
        for _ in range(cc):
            confirms.append(_CONF.unpack_from(core, pos))
            pos += _CONF.size
        (ec,) = struct.unpack_from("<I", core, pos)
        pos += 4
        if ec * _ENT.size != len(core) - pos:
            return None
        entries = []
        for _ in range(ec):
            entries.append(_ENT.unpack_from(core, pos))
            pos += _ENT.size
    except struct.error:
        return None
    return ver, kind, proj, et, bh, fh, confirms, entries


def differing_uids(a, b):
    """The user IDs for which two parsed cores differ in a confirm or an entry."""
    out = set()
    for ia in (6, 7):
        da = {x[0]: x for x in a[ia]}
        db = {x[0]: x for x in b[ia]}
        for u in set(da) | set(db):
            if da.get(u) != db.get(u):
                out.add(u)
    return out
