"""Fetcher A: reading the Kessler files (08 section 9, "Who is in the file", and "Fetch").

The XML is read with expat, set up to follow the rulebook exactly:
 * a document type declaration refuses the file;
 * the text of a child is its character data, CDATA included, comments left out;
 * only the five XML entities and numbered references are decoded (without a doctype that is all expat does);
 * a child that has an element or a processing instruction inside it has no text;
 * the characters ]]> in character data are text, which expat alone would refuse.
Nothing here is shared with the other fetchers.
"""
import re
from xml.parsers import expat

U32_MAX = (1 << 32) - 1
I63_MAX = (1 << 63) - 1

_DIGITS = re.compile(r"[0-9]+")
_TOTAL = re.compile(r"([0-9]+)(?:\.([0-9]*))?")


def _xmldecl(version, encoding, standalone):
    """XML 1.x only, whatever the installed libexpat takes (older ones read "2.0" and "01.0")."""
    if re.fullmatch(r"1\.[0-9]+", version or "") is None:
        raise Unusable("XML declaration: version")


class Unusable(Exception):
    """The file is not used (not well-formed, has a doctype, ...): try again later."""


_MARK = re.compile(r"<!--|<!\[CDATA\[|<\?|\]\]>")
_ENDS = {"<!--": "-->", "<![CDATA[": "]]>", "<?": "?>"}


def _cdata_end_as_text(data):
    """The file with each ]]> that does not close a CDATA section written as ]]&gt;, so that expat reads it as the
    three characters. Comments, CDATA sections and processing instructions are stepped over whole. The marks are
    ASCII, which every encoding expat takes apart from UTF-16 has at the same bytes: Latin-1 keeps those as they are."""
    head = data[:2]
    codec = "utf-16-le" if head in (b"\xff\xfe", b"<\0") else "utf-16-be" if head in (b"\xfe\xff", b"\0<") else "latin-1"
    if "]]>".encode(codec) not in data:
        return data
    try:
        s = data.decode(codec)
    except UnicodeDecodeError:
        return data                             # expat refuses it
    out, i = [], 0
    while True:
        m = _MARK.search(s, i)
        if m is None:
            break
        if m.group() == "]]>":
            out += s[i:m.start()], "]]&gt;"
            i = m.end()
            continue
        end = s.find(_ENDS[m.group()], m.end())
        if end < 0:
            break                               # never closed: expat refuses it
        end += len(_ENDS[m.group()])
        out.append(s[i:end])
        i = end
    out.append(s[i:])
    return "".join(out).encode(codec)


class _Kid:
    __slots__ = ("name", "parts", "inner")

    def __init__(self, name):
        self.name, self.parts, self.inner = name, [], False

    @property
    def text(self):
        """None when the element has an element or a processing instruction inside it."""
        return None if self.inner else "".join(self.parts)


class _Top:
    """A child of the top element, with its own children."""
    __slots__ = ("name", "parts", "inner", "kids")

    def __init__(self, name):
        self.name, self.parts, self.inner, self.kids = name, [], False, []

    @property
    def text(self):
        return None if self.inner else "".join(self.parts)


def parse_children(data):
    """Returns the list of the children of the top element (in document order), each a _Top whose
    .kids are its children. Raises Unusable if the document is not well-formed or has a doctype."""
    st = {"depth": 0, "top": None, "kid": None}
    out = []

    def start(name, attrs):
        d = st["depth"] + 1
        st["depth"] = d
        if d == 2:
            st["top"] = _Top(name)
        elif d == 3:
            st["top"].inner = True
            st["kid"] = _Kid(name)
        elif d >= 4:
            st["top"].inner = True
            st["kid"].inner = True

    def end(name):
        d = st["depth"]
        if d == 3:
            st["top"].kids.append(st["kid"])
            st["kid"] = None
        elif d == 2:
            out.append(st["top"])
            st["top"] = None
        st["depth"] = d - 1

    def chars(s):
        d = st["depth"]
        if d == 2:
            st["top"].parts.append(s)
        elif d == 3:
            st["kid"].parts.append(s)

    def pi(target, data_):
        d = st["depth"]
        if d >= 2:
            st["top"].inner = True
        if d >= 3:
            st["kid"].inner = True

    def doctype(*a):
        raise Unusable("document type declaration")

    p = expat.ParserCreate()
    p.XmlDeclHandler = _xmldecl
    p.buffer_text = False
    p.StartElementHandler = start
    p.EndElementHandler = end
    p.CharacterDataHandler = chars
    p.ProcessingInstructionHandler = pi
    p.StartDoctypeDeclHandler = doctype
    try:
        p.Parse(_cdata_end_as_text(data), True)
    except Unusable:
        raise
    except expat.ExpatError as e:
        raise Unusable("not well-formed: %s" % e)
    except Exception as e:                      # anything else is also "not used"
        raise Unusable("cannot read: %r" % (e,))
    return out


def _digits_to_int(text, limit):
    """ASCII digits only, at least one, nothing around them; returns the number, or None if text is not
    that or the number is above `limit`."""
    if text is None or not _DIGITS.fullmatch(text):
        return None
    t = text.lstrip("0") or "0"
    if len(t) > 12:
        return None
    n = int(t)
    return n if n <= limit else None


def read_milli(text):
    """08 section 9 Entries: the digits before the point, then the first three digits after it, missing
    digits counted as 0, no floating point. Returns None if text is not a total_credit of the rule, or
    is above 2^63 - 1 in thousandths."""
    if text is None:
        return None
    m = _TOTAL.fullmatch(text)
    if not m:
        return None
    ip = (m.group(1)).lstrip("0") or "0"
    if len(ip) > 19:
        return None
    frac = (m.group(2) or "")[:3].ljust(3, "0")
    milli = int(ip) * 1000 + int(frac)
    return milli if milli <= I63_MAX else None


def parse_user_file(data):
    """Returns {user_id: (name, team, milli)} for the users that are in the file. Raises Unusable."""
    tops = parse_children(data)
    by_id = {}
    for el in tops:
        if el.name != "user":
            continue
        # "exactly one `id` child whose text is ASCII digits only ...": the element has exactly one id
        # child, and that child's text is such a number (RESULTS.md F1, the reading B and C take; an id
        # child with other text next to a readable one leaves the element with no ID).
        kids = [k for k in el.kids if k.name == "id"]
        if len(kids) != 1:
            continue
        n = _digits_to_int(kids[0].text, U32_MAX)
        if n is None or n < 1:
            continue
        by_id.setdefault(n, []).append(el)
    out = {}
    for uid, els in by_id.items():
        if len(els) != 1:
            continue
        el = els[0]
        names = [k for k in el.kids if k.name == "name"]
        if len(names) != 1 or names[0].text is None:
            continue
        teams = [k for k in el.kids if k.name == "teamid"]
        if len(teams) > 1:
            continue
        team = 0
        if teams:
            team = _digits_to_int(teams[0].text, U32_MAX)
            if team is None:
                continue
        creds = [k for k in el.kids if k.name == "total_credit"]
        if len(creds) != 1:
            continue
        milli = read_milli(creds[0].text)
        if milli is None:
            continue
        out[uid] = (names[0].text, team, milli)
    return out


def parse_update_time(data):
    """The `update_time` of tables.xml: exactly one child of the top element with that name, digits only.
    Raises Unusable."""
    tops = parse_children(data)
    ups = [t for t in tops if t.name == "update_time"]
    # 08 section 9 Fetch: exactly one, digits only, no sign; an element or a PI inside leaves no text.
    if len(ups) != 1:
        raise Unusable("no single update_time")
    t = ups[0].text
    if t is None or not _DIGITS.fullmatch(t):
        raise Unusable("update_time is not a whole number")
    return int(t)
