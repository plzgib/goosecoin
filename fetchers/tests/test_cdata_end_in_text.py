"""The characters ]]> in the text of Kessler's files, which XML does not allow and an export can still hold, are
text like any other (08 section 9, "Who is in the file"). Every case goes to the three readers, with one answer."""
import time

import pytest

import kessler
import xmldiff as X
from fetchers.a import kxml as A
from fetchers.b import files as B
from fetchers.c import xmlread as C

NAME = "<users><user><id>7</id><name>%s</name><total_credit>1.5</total_credit></user></users>"
FILE = "<users>%s<user><id>7</id><name>x</name><total_credit>1.5</total_credit></user></users>"
REFUSED = ("refused",)


def named(name):
    return ("ok", ((7, (name, 0, 1500)),))


def one_answer(data):
    outs = {k: X.run(f, data) for k, f in X.READERS.items()}
    assert len(set(outs.values())) == 1, (data[:200], outs)
    return outs["a"]


# what stands in the name element, and the name that is read
NAMES = {
    "a ]]> b": "a ]]> b",
    "]]>": "]]>",
    "]]]>": "]]]>",
    "]]>]]>": "]]>]]>",
    "]]&gt; ]]&#62;": "]]> ]]>",
    "]]>&gt;&amp;gt;": "]]>>&gt;",
    "[goose:abcdefghijklmnop]]>": "[goose:abcdefghijklmnop]]>",
    "<![CDATA[a]]>]]>b": "a]]>b",
    "]]><![CDATA[<b>]]>": "]]><b>",
    "<![CDATA[<!--]]>]]><!-- ]]> -->": "<!--]]>",
    "]<!-- c -->]>": "]]>",
    "]]<!-- c -->>": "]]>",
    "<!-- <![CDATA[ -->]]>": "]]>",
    "<!-- <? -->]]>": "]]>",
    "]] >": "]] >",
    "\u00e9 ]]> \U0001f986": "\u00e9 ]]> \U0001f986",
}


@pytest.mark.parametrize("encoding", ["utf-8", "utf-16-le", "utf-16-be"])
@pytest.mark.parametrize("inner", sorted(NAMES))
def test_in_a_name(inner, encoding):
    data = ("" if encoding == "utf-8" else "\ufeff") + NAME % inner
    assert one_answer(data.encode(encoding)) == named(NAMES[inner])


def test_in_a_one_byte_encoding():
    data = '<?xml version="1.0" encoding="%s"?>' + NAME % "\u00e9 ]]>"
    for encoding in ("iso-8859-1", "windows-1252"):
        assert one_answer((data % encoding).encode(encoding)) == named("\u00e9 ]]>")


@pytest.mark.parametrize("before", ["]]>", "<other>]]></other>", "<user>]]><id>8</id></user>", '<other a="]]>" b="]]>"/>',
                                    "<?p <![CDATA[ ?>]]>", "<?p ]]> ?>", "<![CDATA[<?]]>]]>"])
def test_elsewhere_in_the_file(before):
    assert one_answer((FILE % before).encode()) == named("x")


@pytest.mark.parametrize("child", ["<id>]]></id>", "<id>7]]></id>", "<id>8</id><teamid>7]]></teamid>",
                                   "<id>8</id><total_credit>1]]></total_credit>"])
def test_a_number_with_it_is_no_number(child):
    assert one_answer((FILE % ("<user><name>n</name>%s</user>" % child)).encode()) == named("x")


def test_a_processing_instruction_still_leaves_no_text():
    assert one_answer((NAME % "a<?p ]]> ?>]]>").encode()) == ("ok", ())


@pytest.mark.parametrize("data", ["]]>" + NAME % "x", NAME % "x" + "]]>", NAME % "]]> & b", NAME % "]]><b>",
                                  NAME % "]]><!-- a -- b -->", NAME % "]]><!-- a", NAME % "]]><![CDATA[ a",
                                  NAME % "]]><? a", NAME % "<b ]]>", NAME % "<b ]]>/>", NAME % "<b></b ]]>",
                                  NAME % "]]>\x01", "<!DOCTYPE users []]>" + NAME % "x",
                                  '<!DOCTYPE users [<!ENTITY e "x">]>' + NAME % "]]>"])
def test_a_file_with_another_fault_is_still_refused(data):
    assert one_answer(data.encode()) == REFUSED


@pytest.mark.parametrize("inner, want", [("<n>a ]]> b</n><update_time>1796046304</update_time>", 1796046304),
                                         ("]]><update_time>1796046304</update_time>", 1796046304),
                                         ("<update_time>1796046304]]></update_time>", None),
                                         ("<update_time><![CDATA[1796046304]]></update_time>", 1796046304)])
def test_in_tables_xml(inner, want):
    got = []
    for read in (A.parse_update_time, B.read_update_time, C.read_update_time):
        try:
            got.append(read(("<tables>%s</tables>" % inner).encode()))
        except Exception:
            got.append(None)
    assert got == [want] * 3


def test_the_stand_in_can_write_it():
    data = kessler.user_xml([{"id": 7, "name": "<a & ]]>", "total_credit": "1.5"}]).encode()
    assert b"]]>" in data and one_answer(data) == named("<a & ]]>")


def test_many_of_them_are_read_in_one_pass():
    name = "]]>" * 100000 + "<!-- c -->" * 20000
    start = time.monotonic()
    assert one_answer((NAME % name).encode()) == named("]]>" * 100000)
    assert one_answer((NAME % (name + "<!--" * 100000)).encode()) == REFUSED
    assert time.monotonic() - start < 20
