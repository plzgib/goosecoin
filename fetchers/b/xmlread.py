"""A small XML reader written for 08 §9 "Who is in the file".

It builds a tree of elements. Of each element it keeps the child elements and the **text**: the character
data with CDATA included and comments left out, entities decoded (only the five of XML and numbered
character references). An element that has a child element or a processing instruction inside it has no
text (`text()` is None). A document that is not well-formed, or that has a document type declaration,
raises XMLError, with one exception (08 §9): the characters ]]> in character data are text.
"""
import codecs
import re


class XMLError(Exception):
    pass


class Element:
    __slots__ = ("name", "children", "parts", "mixed")

    def __init__(self, name):
        self.name = name
        self.children = []
        self.parts = []
        self.mixed = False          # has a child element or a processing instruction

    def text(self):
        return None if self.mixed else "".join(self.parts)


_NAME = r"[A-Za-z_:À-˿Ͱ-ͽͿ-῿‌-‍⁰-↏Ⰰ-⿯、-퟿豈-﷏ﷰ-�\U00010000-\U000EFFFF][A-Za-z0-9_:.\-·À-˿̀-ͯͰ-ͽͿ-῿‌-‍‿-⁀⁰-↏Ⰰ-⿯、-퟿豈-﷏ﷰ-�\U00010000-\U000EFFFF]*"
_NAME_RE = re.compile(_NAME)
_WS = " \t\n"
_BAD_CHAR = re.compile("[^\x09\x0A\x20-퟿-�\U00010000-\U0010FFFF]")
# a character reference may name U+000D (only a raw carriage return is turned into a newline)
_BAD_REF_CHAR = re.compile("[^\x09\x0A\x0D\x20-\uD7FF\uE000-\uFFFD\U00010000-\U0010FFFF]")
_SPECIAL = re.compile(r"[<&]")
# XML 1.0 production 23, checked the way expat checks it: version 1.x, then encoding, then standalone
_S = "[ \t\n\r]"
_DECL = re.compile(
    "<\\?xml" + _S + "+version" + _S + "*=" + _S + "*(?:\"1\\.[0-9]+\"|'1\\.[0-9]+')"
    "(?:" + _S + "+encoding" + _S + "*=" + _S + "*(?:\"([A-Za-z][A-Za-z0-9._-]*)\"|'([A-Za-z][A-Za-z0-9._-]*)'))?"
    "(?:" + _S + "+standalone" + _S + "*=" + _S + "*(?:\"(?:yes|no)\"|'(?:yes|no)'))?"
    + _S + "*\\?>")
_REF = re.compile(r"&(?:(amp|lt|gt|quot|apos)|#([0-9]+)|#x([0-9a-fA-F]+));")
_ATTR = re.compile(r"[ \t\n]+(" + _NAME + r")[ \t\n]*=[ \t\n]*(?:\"([^<\"]*)\"|'([^<']*)')")
_ENT = {"amp": "&", "lt": "<", "gt": ">", "quot": '"', "apos": "'"}


def _charref(m):
    if m.group(1):
        return _ENT[m.group(1)]
    n = int(m.group(2)) if m.group(2) else int(m.group(3), 16)
    if n > 0x10FFFF:
        raise XMLError("bad character reference")
    c = chr(n)
    if _BAD_REF_CHAR.match(c):
        raise XMLError("character reference to a character XML does not allow")
    return c


def _check_attr_value(v):
    pos = 0
    while True:
        i = v.find("&", pos)
        if i < 0:
            return
        m = _REF.match(v, i)
        if not m:
            raise XMLError("bad reference in attribute")
        _charref(m)
        pos = m.end()


def _declared(s):
    """The encoding named in the XML declaration at the start of s, None without one. Raises XMLError
    for a declaration that is not well-formed."""
    if not (s.startswith("<?xml") and len(s) > 5 and s[5] in _WS + "\r?"):
        return None, 0
    m = _DECL.match(s)
    if not m:
        raise XMLError("XML declaration not well-formed")
    return (m.group(1) or m.group(2)), m.end()


def _byte_table(name):
    """For an encoding expat does not know itself, Python's expat module asks the Python codec of that
    name for the 256 single bytes, with "replace": 256 characters back make a table, and a byte that
    came back as U+FFFD is not allowed. None when there is no such table (expat refuses the file)."""
    try:
        info = codecs.lookup(name)
        out = bytes(range(256)).decode(info.name, errors="replace")
    except Exception:
        return None
    return out if len(out) == 256 else None


def decode(data):
    """The bytes of a document as text, in the encoding expat would use: a byte order mark first, then
    the encoding of the XML declaration, UTF-8 without one. Raises XMLError."""
    b = bytes(data)
    utf16 = None
    if b.startswith(b"\xef\xbb\xbf"):
        b = b[3:]                                   # the declaration, if any, still names the encoding
    elif b.startswith(b"\xff\xfe") or b.startswith(b"<\x00?\x00"):
        utf16 = "utf-16-le"
    elif b.startswith(b"\xfe\xff") or b.startswith(b"\x00<\x00?"):
        utf16 = "utf-16-be"
    if utf16 is not None:
        if b[:2] in (b"\xff\xfe", b"\xfe\xff"):
            b = b[2:]
        try:
            s = b.decode(utf16)
        except UnicodeDecodeError as e:
            raise XMLError("not UTF-16") from e
        name, _ = _declared(s)
        if name is not None and not name.lower().startswith("utf-16"):
            raise XMLError("encoding specified in XML declaration is incorrect")
        return s
    name, _ = _declared(b.decode("latin-1"))
    enc = "utf-8"
    if name is not None:
        low = name.lower()
        if low.startswith("utf-16"):
            raise XMLError("encoding specified in XML declaration is incorrect")
        if low in ("utf-8", "iso-8859-1", "us-ascii"):
            enc = low
        else:
            table = _byte_table(name)
            if table is None:
                raise XMLError("unknown or multi-byte encoding")
            s = "".join(table[x] for x in b)
            if "\ufffd" in s:
                raise XMLError("a byte the declared encoding does not have")
            return s
    try:
        return b.decode(enc)
    except UnicodeDecodeError as e:
        raise XMLError("not %s" % enc) from e


def parse(data):
    """bytes (or str) -> root Element. Raises XMLError."""
    if isinstance(data, (bytes, bytearray)):
        s = decode(data)
    else:
        s = data
        if s.startswith("\ufeff"):
            s = s[1:]
    s = s.replace("\r\n", "\n").replace("\r", "\n")      # XML 1.0 section 2.11
    if _BAD_CHAR.search(s):
        raise XMLError("a character that XML does not allow")
    _, i = _declared(s)
    n = len(s)
    root = None
    stack = []

    def skip_misc_ws(i):
        while i < n and s[i] in _WS:
            i += 1
        return i

    while True:
        if not stack:
            i = skip_misc_ws(i)
            if i >= n:
                break
            if s[i] != "<":
                raise XMLError("text outside the root element")
        else:
            m = _SPECIAL.search(s, i)
            j = m.start() if m else n
            if j > i:
                stack[-1].parts.append(s[i:j])
            if not m:
                raise XMLError("unclosed element")
            i = j
            if s[i] == "&":
                m = _REF.match(s, i)
                if not m:
                    raise XMLError("bad reference")
                stack[-1].parts.append(_charref(m))
                i = m.end()
                continue
        # s[i] == "<"
        if s.startswith("<!--", i):
            j = s.find("-->", i + 4)
            if j < 0:
                raise XMLError("unterminated comment")
            body = s[i + 4:j]
            if "--" in body or body.endswith("-"):
                raise XMLError("-- inside a comment")
            i = j + 3
        elif s.startswith("<![CDATA[", i):
            if not stack:
                raise XMLError("CDATA outside the root element")
            j = s.find("]]>", i + 9)
            if j < 0:
                raise XMLError("unterminated CDATA")
            stack[-1].parts.append(s[i + 9:j])
            i = j + 3
        elif s.startswith("<!DOCTYPE", i) or s.startswith("<!doctype", i):
            raise XMLError("document type declaration")
        elif s.startswith("<!", i):
            raise XMLError("markup declaration")
        elif s.startswith("<?", i):
            m = _NAME_RE.match(s, i + 2)
            if not m:
                raise XMLError("bad processing instruction")
            if m.group(0).lower() == "xml":
                raise XMLError("XML declaration not at the start")
            j = s.find("?>", m.end())
            if j < 0:
                raise XMLError("unterminated processing instruction")
            if m.end() < j and s[m.end()] not in _WS:
                raise XMLError("bad processing instruction")
            if stack:
                stack[-1].mixed = True
            i = j + 2
        elif s.startswith("</", i):
            m = _NAME_RE.match(s, i + 2)
            if not m or not stack or stack[-1].name != m.group(0):
                raise XMLError("mismatched end tag")
            k = m.end()
            while k < n and s[k] in _WS:
                k += 1
            if k >= n or s[k] != ">":
                raise XMLError("bad end tag")
            stack.pop()
            i = k + 1
            if not stack:
                # nothing but misc may follow
                pass
        else:
            m = _NAME_RE.match(s, i + 1)
            if not m:
                raise XMLError("bad start tag")
            if not stack and root is not None:
                raise XMLError("more than one root element")
            el = Element(m.group(0))
            k = m.end()
            seen = set()
            while True:
                am = _ATTR.match(s, k)
                if not am:
                    break
                if am.group(1) in seen:
                    raise XMLError("duplicate attribute")
                seen.add(am.group(1))
                _check_attr_value(am.group(2) if am.group(2) is not None else am.group(3))
                k = am.end()
            while k < n and s[k] in _WS:
                k += 1
            if stack:
                stack[-1].children.append(el)
                stack[-1].mixed = True
            else:
                root = el
            if s.startswith("/>", k):
                i = k + 2
            elif k < n and s[k] == ">":
                stack.append(el)
                i = k + 1
            else:
                raise XMLError("bad start tag")
    if stack or root is None:
        raise XMLError("no complete root element")
    return root
