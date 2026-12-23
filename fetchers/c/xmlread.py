"""08 section 9: the Kessler user file read as XML with expat, `code(addr)`, the decimal reading of
total_credit. Nothing here touches the network."""
import base64
import hashlib
import re
from xml.parsers import expat


def _xmldecl(version, encoding, standalone):
    """XML 1.x only, whatever the installed libexpat takes (older ones read "2.0" and "01.0")."""
    if re.fullmatch(r"1\.[0-9]+", version or "") is None:
        raise XmlRefused("XML declaration: version")


class XmlRefused(Exception):
    """The file is not well-formed XML, or has a document type declaration: it is not used."""


# ---------------------------------------------------------------- the code (08 section 9, "The code")

def code_of(addr):
    """goose: and the first 16 characters of lowercase base32 (no padding) of SHA3-256("goosecoin|sci-code|" || addr)"""
    d = hashlib.sha3_256(b"goosecoin|sci-code|" + addr).digest()
    return "goose:" + base64.b32encode(d).decode("ascii").lower().rstrip("=")[:16]


_CODE_RE = re.compile(r"\[goose:[a-z2-7]{16}\]")


def shows_code(name, addr):
    """A name shows code(addr) when it holds exactly one match of the pattern and that match is
    [ code(addr) ]. Two matches show nothing, also when both are the same code."""
    found = _CODE_RE.findall(name)
    return len(found) == 1 and found[0] == "[" + code_of(addr) + "]"


# ---------------------------------------------------------------- the tree

# a comment, a CDATA section or a processing instruction, whole (to the end of the file if it is not closed), or
# a ]]> that belongs to none of them
_PIECE = re.compile(r"<!--.*?(?:-->|\Z)|<!\[CDATA\[.*?(?:\]\]>|\Z)|<\?.*?(?:\?>|\Z)|\]\]>", re.DOTALL)


def _parse(p, data):
    """Gives the whole file to the expat parser p. The characters ]]> in character data are text (08 section 9), but
    expat takes them only as ]]&gt;, so they are handed over like that."""
    codec = {b"\xff\xfe": "utf-16-le", b"<\0": "utf-16-le",
             b"\xfe\xff": "utf-16-be", b"\0<": "utf-16-be"}.get(bytes(data[:2]), "latin-1")     # latin-1: byte for byte
    try:
        if "]]>".encode(codec) in data:
            text = _PIECE.sub(lambda m: "]]&gt;" if m[0] == "]]>" else m[0], data.decode(codec))
            data = text.encode(codec)
    except UnicodeDecodeError:
        pass                            # not UTF-16: expat refuses it
    try:
        p.Parse(data, True)
    except expat.ExpatError as e:
        raise XmlRefused("not well-formed: %s" % e)


def _parse_tree(data):
    """Returns the `user` elements (children of the top element) as lists of (child name, text or None).
    The text of a child is its character data with CDATA included and comments left out; a child with an
    element or a processing instruction inside has text None."""
    users = []
    st = {"depth": 0, "user": None, "child": None}
    p = expat.ParserCreate()
    p.XmlDeclHandler = _xmldecl

    def start(name, attrs):
        st["depth"] += 1
        d = st["depth"]
        if d == 2:
            st["user"] = [] if name == "user" else None
        elif d == 3:
            if st["user"] is not None:
                st["child"] = [name, [], False]
        elif d >= 4:
            if st["child"] is not None:
                st["child"][2] = True

    def end(name):
        d = st["depth"]
        if d == 3 and st["child"] is not None:
            c = st["child"]
            st["user"].append((c[0], None if c[2] else "".join(c[1])))
            st["child"] = None
        elif d == 2 and st["user"] is not None:
            users.append(st["user"])
            st["user"] = None
        st["depth"] = d - 1

    def chars(s):
        if st["depth"] == 3 and st["child"] is not None:
            st["child"][1].append(s)

    def pi(target, s):
        if st["child"] is not None:
            st["child"][2] = True

    def doctype(*a):
        raise XmlRefused("document type declaration")

    p.StartElementHandler = start
    p.EndElementHandler = end
    p.CharacterDataHandler = chars
    p.ProcessingInstructionHandler = pi
    p.StartDoctypeDeclHandler = doctype
    _parse(p, data)
    return users


_DIGITS = re.compile(r"[0-9]+")
_CREDIT = re.compile(r"([0-9]+)(?:\.([0-9]*))?")
U32, I63 = (1 << 32) - 1, (1 << 63) - 1


def _num(text, limit):
    """text is ASCII digits only (checked by the caller); the number it writes if at most `limit`, else None."""
    s = text.lstrip("0") or "0"
    if len(s) > 20:
        return None
    n = int(s)
    return n if n <= limit else None


class Row:
    __slots__ = ("name", "team", "milli")

    def __init__(self, name, team, milli):
        self.name, self.team, self.milli = name, team, milli

    def __repr__(self):
        return "Row(%r, team=%d, milli=%d)" % (self.name, self.team, self.milli)


def milli_of(text):
    """total_credit as thousandths: the digits before the point, then the first three digits after it,
    missing digits counted as 0. Text only; never a float. None if the text is not of the allowed form
    or is above 2^63 - 1."""
    m = _CREDIT.fullmatch(text)
    if m is None:
        return None
    whole, frac = m.group(1), m.group(2) or ""
    w = whole.lstrip("0") or "0"
    if len(w) > 19:
        return None
    v = int(w) * 1000 + int((frac + "000")[:3])
    return v if v <= I63 else None


def _row(kids):
    names = [t for n, t in kids if n == "name"]
    if len(names) != 1 or names[0] is None:
        return None
    teams = [t for n, t in kids if n == "teamid"]
    if len(teams) > 1:
        return None
    team = 0
    if teams:
        t = teams[0]
        if t is None or _DIGITS.fullmatch(t) is None:
            return None
        team = _num(t, U32)
        if team is None:
            return None
    credits = [t for n, t in kids if n == "total_credit"]
    if len(credits) != 1 or credits[0] is None:
        return None
    milli = milli_of(credits[0])
    if milli is None:
        return None
    return Row(names[0], team, milli)


def read_users(data):
    """{user_id: Row} of the users that are in the file (08 section 9, "Who is in the file").
    Raises XmlRefused for a file that is not used."""
    by_id = {}
    for kids in _parse_tree(data):
        ids = [t for n, t in kids if n == "id"]
        if len(ids) != 1 or ids[0] is None or _DIGITS.fullmatch(ids[0]) is None:
            continue
        n = _num(ids[0], U32)
        if n is None or n < 1:
            continue
        by_id.setdefault(n, []).append(kids)
    out = {}
    for n, lst in by_id.items():
        if len(lst) != 1:
            continue
        row = _row(lst[0])
        if row is not None:
            out[n] = row
    return out


def read_update_time(data):
    """update_time of tables.xml: the text of the one `update_time` child of the top element."""
    found = []
    st = {"depth": 0, "cur": None}
    p = expat.ParserCreate()
    p.XmlDeclHandler = _xmldecl

    def start(name, attrs):
        st["depth"] += 1
        if st["depth"] == 2 and name == "update_time":
            st["cur"] = []
        elif st["depth"] > 2 and st["cur"] is not None:
            st["cur"].append(None)

    def end(name):
        if st["depth"] == 2 and st["cur"] is not None:
            found.append(None if None in st["cur"] else "".join(st["cur"]))
            st["cur"] = None
        st["depth"] -= 1

    def chars(s):
        if st["depth"] == 2 and st["cur"] is not None:
            st["cur"].append(s)

    def pi(target, s):
        # a processing instruction inside update_time leaves it with no text, as in A and B (08 section 9)
        if st["depth"] == 2 and st["cur"] is not None:
            st["cur"].append(None)

    def doctype(*a):
        raise XmlRefused("document type declaration")

    p.StartElementHandler, p.EndElementHandler, p.CharacterDataHandler = start, end, chars
    p.ProcessingInstructionHandler = pi
    p.StartDoctypeDeclHandler = doctype
    _parse(p, data)
    # ASCII digits only, nothing before or after them (the reading A and B take)
    if len(found) != 1 or found[0] is None or _DIGITS.fullmatch(found[0]) is None:
        raise XmlRefused("no usable update_time")
    return _num(found[0], (1 << 63) - 1)
