"""Wallet records (08 section 10.1, 10.2) as objects with a cached signature verdict, and the order in
which an oracle prefers one record to another (10.3)."""
import hashlib

from goose3 import records as R
from goose3.errors import CodecError


class Rec:
    __slots__ = ("type", "raw", "obj", "h", "uid", "made", "addr", "agreed", "_valid")

    def __init__(self, rtype, raw, obj):
        self.type, self.raw, self.obj = rtype, raw, obj
        self.h = hashlib.sha3_256(rtype.encode() + b"|" + raw).hexdigest()
        self.uid, self.made, self.addr = obj.user_id, obj.made, obj.addr
        self.agreed = getattr(obj, "agreed", 0)
        self._valid = None

    def valid(self, params):
        """A(pk) == addr, sig verifies, and with agreed 1 the old_sig verifies (10.1, 10.2)."""
        if self._valid is None:
            if self.type == "request":
                ok, ag = R.verify_request(params, self.obj)
                self._valid = bool(ok and (not self.agreed or ag))
            else:
                self._valid = bool(R.verify_keep(params, self.obj))
            if self._valid:
                _keep(self)
        return self._valid

    def key(self):
        """smaller is better: highest made; for requests agreed 1 before 0; then the lower bytes"""
        if self.type == "request":
            return (-self.made, -self.agreed, self.raw)
        return (-self.made, 0, self.raw)

    def wire(self):
        return {"type": self.type, "hex": self.raw.hex()}


_intern = {}                               # (type, bytes) -> the Rec, only of records whose signatures checked


def _keep(r):
    if len(_intern) > 40000:
        for kk in list(_intern)[:20000]:
            del _intern[kk]
    _intern[(r.type, r.raw)] = r


def get_rec(rtype, raw):
    """Decode the layout. Raises CodecError for bytes that are not that record."""
    raw = bytes(raw)
    k = (rtype, raw)
    r = _intern.get(k)
    if r is not None:
        return r
    if rtype == "request":
        obj = R.decode_request(raw)
    elif rtype == "keep":
        obj = R.decode_keep(raw)
    else:
        raise CodecError("unknown record type")
    return Rec(rtype, raw, obj)


def better(a, b):
    return a.key() < b.key()
