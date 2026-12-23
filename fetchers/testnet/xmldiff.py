"""Differential check of the three fetchers' readers of Kessler's user file (08 §9 "Who is in the file")
and of code(addr): the same bytes go to all three and the answers are compared.

    python3 fetchers/testnet/xmldiff.py [N_RANDOM]
"""
import os, random, sys
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from common import ROOT  # noqa: F401  (puts chain3 on the path)
from fetchers.a import kxml as A
from fetchers.a import core as Acore
from fetchers.b import files as B
from fetchers.c import xmlread as C


def run(fn, data):
    try:
        out = fn(data)
    except Exception as e:
        return ("refused",)
    norm = {}
    for k, v in out.items():
        if hasattr(v, "milli"):
            v = (v.name, v.team, v.milli)
        norm[k] = tuple(v)
    return ("ok", tuple(sorted(norm.items())))


READERS = {"a": A.parse_user_file, "b": B.read_users, "c": C.read_users}

U = '<user><id>%s</id><name>%s</name><total_credit>%s</total_credit>%s</user>'
CASES = {
    "plain": U % ("7", "x", "1.5", "<teamid>79</teamid>"),
    "two id, one bad": "<user><id>7</id><id>abc</id><name>x</name><total_credit>1</total_credit></user>",
    "two id, both good": "<user><id>7</id><id>8</id><name>x</name><total_credit>1</total_credit></user>",
    "two id, same": "<user><id>7</id><id>7</id><name>x</name><total_credit>1</total_credit></user>",
    "id 007": U % ("007", "x", "1", ""),
    "id 0": U % ("0", "x", "1", ""),
    "id 2^32": U % ("4294967296", "x", "1", ""),
    "id 2^32-1": U % ("4294967295", "x", "1", ""),
    "id spaces": U % (" 7 ", "x", "1", ""),
    "id plus": U % ("+7", "x", "1", ""),
    "id cdata": U % ("<![CDATA[7]]>", "x", "1", ""),
    "id comment split": U % ("7<!-- c -->1", "x", "1", ""),
    "id with element": U % ("7<b/>", "x", "1", ""),
    "id with PI": U % ("7<?p x?>", "x", "1", ""),
    "id charref": U % ("&#55;", "x", "1", ""),
    "id fullwidth digit": U % ("７", "x", "1", ""),
    "id arabic-indic digit": U % ("٧", "x", "1", ""),
    "dup ids": U % ("7", "x", "1", "") + U % ("7", "y", "2", ""),
    "name entity": U % ("7", "a &amp; b &lt;&gt;&quot;&apos;", "1", ""),
    "name empty": U % ("7", "", "1", ""),
    "name missing": "<user><id>7</id><total_credit>1</total_credit></user>",
    "two names": "<user><id>7</id><name>x</name><name>y</name><total_credit>1</total_credit></user>",
    "name with element": U % ("7", "a<i>b</i>", "1", ""),
    "name cdata": U % ("7", "<![CDATA[a<b]]>", "1", ""),
    "name comment": U % ("7", "a<!--z-->b", "1", ""),
    "name newline crlf": U % ("7", "a\r\nb", "1", ""),
    "name charref cr": U % ("7", "a&#13;b", "1", ""),
    "team empty": U % ("7", "x", "1", "<teamid></teamid>"),
    "team 2": U % ("7", "x", "1", "<teamid>79</teamid><teamid>79</teamid>"),
    "team spaces": U % ("7", "x", "1", "<teamid> 79</teamid>"),
    "team big": U % ("7", "x", "1", "<teamid>4294967296</teamid>"),
    "team 079": U % ("7", "x", "1", "<teamid>079</teamid>"),
    "credit .5": U % ("7", "x", ".5", ""),
    "credit 5.": U % ("7", "x", "5.", ""),
    "credit 1.2345": U % ("7", "x", "1.2345", ""),
    "credit 1e3": U % ("7", "x", "1e3", ""),
    "credit -1": U % ("7", "x", "-1", ""),
    "credit huge": U % ("7", "x", "9223372036854775.807", ""),
    "credit over": U % ("7", "x", "9223372036854775.808", ""),
    "credit leading zeros": U % ("7", "x", "0000000000000000000000001.5", ""),
    "credit spaces": U % ("7", "x", " 1.5", ""),
    "credit two": "<user><id>7</id><name>x</name><total_credit>1</total_credit><total_credit>1</total_credit></user>",
    "credit cdata": U % ("7", "x", "<![CDATA[1.5]]>", ""),
    "nested user": "<x>" + U % ("7", "x", "1", "") + "</x>",
    "attribute": '<user a="1"><id>7</id><name>x</name><total_credit>1</total_credit></user>',
    "unknown child with id inside": "<user><extra><id>9</id></extra><id>7</id><name>x</name><total_credit>1</total_credit></user>",
    "name cdata end": U % ("7", "a ]]> b", "1", ""),
    "name cdata end after cdata": U % ("7", "<![CDATA[a]]>]]>b", "1", ""),
    "cdata end beside comment and PI": "<!-- <![CDATA[ --><?p <!-- ?>" + U % ("7", "x ]]>", "1", "") + "]]>",
    "text in user": "<user>junk<id>7</id><name>x</name><total_credit>1</total_credit></user>",
}
WRAP = '<?xml version="1.0" encoding="utf-8"?>\n<users>\n%s\n</users>\n'
FILES = {k: (WRAP % v).encode() for k, v in CASES.items()}
FILES.update({
    "doctype": b'<?xml version="1.0"?><!DOCTYPE users [<!ENTITY e "x">]><users>' + (U % ("7", "&e;", "1", "")).encode() + b"</users>",
    "undefined entity": (WRAP % (U % ("7", "&nbsp;", "1", ""))).encode(),
    "not well formed": (WRAP % "<user><id>7</id>").encode(),
    "no xml decl": b"<users>" + (U % ("7", "x", "1", "")).encode() + b"</users>",
    "top named other": b"<root>" + (U % ("7", "x", "1", "")).encode() + b"</root>",
    "bom": b"\xef\xbb\xbf" + (WRAP % (U % ("7", "x", "1", ""))).encode(),
    "latin1 decl": ('<?xml version="1.0" encoding="ISO-8859-1"?><users>' + U % ("7", "caf\xe9", "1", "") + "</users>").encode("latin-1"),
    "utf16": ('<?xml version="1.0" encoding="UTF-16"?><users>' + U % ("7", "x", "1", "") + "</users>").encode("utf-16"),
    "control char": (WRAP % (U % ("7", "a\x01b", "1", ""))).encode(),
    "trailing junk": (WRAP % (U % ("7", "x", "1", ""))).encode() + b"<more/>",
    "two roots comment after": (WRAP % (U % ("7", "x", "1", ""))).encode() + b"<!-- end -->",
    "cp1252 decl": ('<?xml version="1.0" encoding="windows-1252"?><users>' + U % ("7", "caf\xe9 \u20ac", "1", "")
                    + "</users>").encode("cp1252"),
    "cp1252 byte it lacks": b'<?xml version="1.0" encoding="windows-1252"?><users>' + (U % ("7", "a", "1", "")).encode()
                            .replace(b">a<", b">\x81<") + b"</users>",
    "koi8-r decl": ('<?xml version="1.0" encoding="koi8-r"?><users>' + U % ("7", "\u0436", "1", "") + "</users>")
                   .encode("koi8-r"),
    "shift_jis decl": ('<?xml version="1.0" encoding="shift_jis"?><users>' + U % ("7", "x", "1", "") + "</users>")
                      .encode(),
    "unknown encoding": ('<?xml version="1.0" encoding="no-such"?><users>' + U % ("7", "x", "1", "") + "</users>")
                        .encode(),
    "us-ascii high byte": b'<?xml version="1.0" encoding="US-ASCII"?><users>' + (U % ("7", "a", "1", "")).encode()
                          .replace(b">a<", b">\xe9<") + b"</users>",
    "utf16 le no bom": ('<?xml version="1.0" encoding="UTF-16LE"?><users>' + U % ("7", "x", "1", "") + "</users>")
                       .encode("utf-16-le"),
    "utf16 decl in utf8": ('<?xml version="1.0" encoding="UTF-16"?><users>' + U % ("7", "x", "1", "") + "</users>")
                          .encode(),
    "utf16 bom utf8 decl": ('<?xml version="1.0" encoding="UTF-8"?><users>' + U % ("7", "x", "1", "") + "</users>")
                           .encode("utf-16"),
    "utf8 bom latin1 decl": b"\xef\xbb\xbf" + ('<?xml version="1.0" encoding="ISO-8859-1"?><users>'
                                              + U % ("7", "caf\xe9", "1", "") + "</users>").encode(),
    "utf8 bom utf16 decl": b"\xef\xbb\xbf" + ('<?xml version="1.0" encoding="UTF-16"?><users>'
                                             + U % ("7", "x", "1", "") + "</users>").encode(),
    "utf8 bom cp1252 decl": b"\xef\xbb\xbf" + ('<?xml version="1.0" encoding="windows-1252"?><users>'
                                              + U % ("7", "x", "1", "") + "</users>").encode(),
    "decl version 1.1": b'<?xml version="1.1"?><users>' + (U % ("7", "x", "1", "")).encode() + b"</users>",
    "decl version 2.0": b'<?xml version="2.0"?><users>' + (U % ("7", "x", "1", "")).encode() + b"</users>",
    "decl standalone first": b'<?xml version="1.0" standalone="yes" encoding="utf-8"?><users></users>',
    "decl no space": b'<?xml version="1.0"encoding="utf-8"?><users></users>',
    "decl crlf": b'<?xml\r\nversion="1.0"\r\n?><users>' + (U % ("7", "x", "1", "")).encode() + b"</users>",
    "decl after space": b' <?xml version="1.0"?><users></users>',
    "decl empty": b'<?xml?><users></users>',
    "name charref cr lf tab": (WRAP % (U % ("7", "a&#13;&#10;&#9;b&#xD;", "1", ""))).encode(),
    "real file": open(os.path.join(os.path.dirname(__file__), "data", "users-2026-11-30.xml"), "rb").read(),
})


def mutate(base, rng):
    b = bytearray(base)
    for _ in range(rng.randint(1, 3)):
        op = rng.random()
        pos = rng.randrange(len(b))
        if op < 0.3:
            del b[pos:pos + rng.randint(1, 4)]
        elif op < 0.6:
            b[pos:pos] = rng.choice([b"<", b">", b"&", b"&amp;", b"<![CDATA[9]]>", b"<!--x-->", b" ", b"0", b"7", b".",
                                     b"<id>8</id>", b"</user><user>", b"]]>", b"]]", b"<![CDATA[", b"-->", b"[goose:abcdefghijklmnop]"])
        else:
            b[pos] = rng.randrange(32, 127)
    return bytes(b)


def main():
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 3000
    diffs = []
    for name, data in FILES.items():
        outs = {k: run(f, data) for k, f in READERS.items()}
        if len(set(outs.values())) != 1:
            diffs.append((name, outs))
    rng = random.Random(7)
    seeds = [FILES[k] for k in CASES]
    for i in range(n):
        data = mutate(rng.choice(seeds), rng)
        outs = {k: run(f, data) for k, f in READERS.items()}
        if len(set(outs.values())) != 1:
            diffs.append(("random %d: %r" % (i, data[40:200]), outs))
    # code(addr)
    for i in range(500):
        addr = bytes(rng.randrange(256) for _ in range(32))
        cs = {Acore.code_of(addr), B.code(addr), C.code_of(addr)}
        if len(cs) != 1:
            diffs.append(("code", cs))
    print("files compared:", len(FILES), "random:", n, "differences:", len(diffs))
    for name, outs in diffs[:60]:
        print("DIFF", name)
        for k, v in sorted(outs.items()) if isinstance(outs, dict) else [("", outs)]:
            print("   ", k, str(v)[:200])


if __name__ == "__main__":
    main()
