"""08 §9 "Who is in the file": each rule of the text."""
import pytest

from fetchers.b import files, xmlread


def doc(*users):
    return ("<?xml version='1.0' encoding='utf-8'?>\n<users>\n" + "".join(users) + "</users>\n").encode()


def user(i="7", name="n", team="5", credit="1.5", extra=""):
    t = "" if team is None else "<teamid>%s</teamid>" % team
    return "<user><id>%s</id><name>%s</name><total_credit>%s</total_credit>%s%s</user>\n" % (i, name, credit, t, extra)


def users(*u):
    return files.read_users(doc(*u))


def test_plain():
    assert users(user()) == {7: ("n", 5, 1500)}


def test_cdata_counts_as_text():
    u = "<user><id><![CDATA[7]]></id><name><![CDATA[a<b&c]]></name><total_credit>2</total_credit></user>"
    assert users(u) == {7: ("a<b&c", 0, 2000)}


def test_comments_do_not_count():
    u = "<user><id>1<!-- x -->2</id><name>a<!--c-->b</name><total_credit>2</total_credit></user>"
    assert users(u) == {12: ("ab", 0, 2000)}


def test_five_entities_and_numbered_references():
    u = user(name="&amp;&lt;&gt;&quot;&apos;&#65;&#x42;")
    assert users(u)[7][0] == "&<>\"'AB"


def test_other_entities_make_the_file_unusable():
    with pytest.raises(xmlread.XMLError):
        users(user(name="a&nbsp;b"))
    with pytest.raises(xmlread.XMLError):
        users(user(name="a&#xD800;b"))
    with pytest.raises(xmlread.XMLError):
        users(user(name="a & b"))


def test_two_id_children_ignored():
    u = "<user><id>7</id><id>8</id><name>n</name><total_credit>1</total_credit></user>"
    assert users(u) == {}


def test_leading_zeros_same_id_and_duplicates():
    assert users(user(i="007")) == {7: ("n", 5, 1500)}
    assert users(user(i="007"), user(i="7")) == {}                       # two elements have ID 7
    assert set(users(user(i="007"), user(i="8"))) == {7, 8}


def test_duplicate_even_if_one_is_otherwise_bad():
    bad = "<user><id>7</id><total_credit>1</total_credit></user>"       # no name
    assert users(user(i="7"), bad) == {}


def test_doctype_refused():
    with pytest.raises(xmlread.XMLError):
        files.read_users(b"<?xml version='1.0'?>\n<!DOCTYPE users [<!ENTITY x 'y'>]>\n<users></users>")
    with pytest.raises(xmlread.XMLError):
        files.read_users(b"<!DOCTYPE users>\n<users></users>")


def test_not_well_formed():
    for bad in (b"<users><user></users>", b"<users></users><users></users>", b"text<users/>", b"",
                b"<users/>]]>", b"<users><a b=1/></users>", b"<users><!-- a -- b --></users>",
                b"<users><a></b></users>", b"<users>\x00</users>", b"\xff\xfe<users/>"):
        with pytest.raises(xmlread.XMLError):
            files.read_users(bad)


def test_child_with_element_or_pi_has_no_text():
    assert users("<user><id>7</id><name>a<b/>c</name><total_credit>1</total_credit></user>") == {}
    assert users("<user><id>7</id><name>a<?pi x?>c</name><total_credit>1</total_credit></user>") == {}
    assert users("<user><id>7<?pi x?></id><name>a</name><total_credit>1</total_credit></user>") == {}
    assert users("<user><id>7</id><name>a</name><total_credit>1<i/></total_credit></user>") == {}
    assert users("<user><id>7</id><name>a</name><total_credit>1</total_credit><teamid>5<i/></teamid></user>") == {}


def test_id_rules():
    for i in (" 7", "7 ", "+7", "-7", "0", "00", "4294967296", "7.0", "٣", "", "0x7", "7\n"):
        assert users(user(i=i)) == {}, repr(i)
    assert users(user(i="4294967295")) == {4294967295: ("n", 5, 1500)}
    assert users(user(i="1")) == {1: ("n", 5, 1500)}
    assert users(user(i="0" * 30 + "9")) == {9: ("n", 5, 1500)}


def test_name_rules():
    assert users("<user><id>7</id><total_credit>1</total_credit></user>") == {}
    assert users("<user><id>7</id><name>a</name><name>b</name><total_credit>1</total_credit></user>") == {}
    assert users("<user><id>7</id><name/><total_credit>1</total_credit></user>") == {7: ("", 0, 1000)}


def test_team_rules():
    assert users(user(team=None))[7][1] == 0
    assert users(user(team="0"))[7][1] == 0
    assert users(user(team="4294967295"))[7][1] == 4294967295
    for t in ("4294967296", "x", " 5", "5 ", "-1", "", "5.0"):
        assert users(user(team=t)) == {}, repr(t)
    assert users(user(extra="<teamid>6</teamid>")) == {}


def test_credit_is_read_as_decimal_text():
    cases = {"100.0004": 100000, "100.0009": 100000, "100.5": 100500, "100.": 100000, "100": 100000,
             "0.001": 1, "0.0019999": 1, "007.25": 7250, "1.23456789": 1234,
             "9223372036854775.807": (1 << 63) - 1, "123456789012345.678901": 123456789012345678}
    for text, milli in cases.items():
        assert files.read_milli(text) == milli, text
    for bad in ("", ".5", "-1", "+1", "1e5", "1E5", "1.2.3", " 1", "1 ", "1,5", "9223372036854775.808",
                "99999999999999999999999", "١", "nan", "inf", "1\n"):
        assert files.read_milli(bad) is None, repr(bad)


def test_credit_exactly_one_child():
    assert users("<user><id>7</id><name>a</name></user>") == {}
    assert users("<user><id>7</id><name>a</name><total_credit>1</total_credit><total_credit>2</total_credit></user>") == {}


def test_user_elements_are_children_of_the_top_element_only():
    d = b"<users><x>" + user().encode() + b"</x></users>"
    assert files.read_users(d) == {}


def test_update_time():
    assert files.read_update_time(b"<tables><update_time>1796046304</update_time></tables>") == 1796046304
    assert files.read_update_time(b"<tables><update_time>x</update_time></tables>") is None
    assert files.read_update_time(b"<tables><update_time>1</update_time><update_time>2</update_time></tables>") is None
    assert files.read_update_time(b"<tables><update_time>1</update_time>") is None


def test_real_file_reads():
    import os
    p = os.path.join(os.path.dirname(__file__), "..", "..", "testnet", "data", "users-2026-11-30.xml")
    got = files.read_users(open(p, "rb").read())
    assert len(got) > 100 and got[1][2] == 694303906945
