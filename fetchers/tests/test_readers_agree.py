"""The three readers of Kessler's files give the same answer for every hand-made file of xmldiff.py,
for a run of changed files, and for the text of update_time (RESULTS.md F1 and F2, 08 section 9 Fetch)."""
import random

import pytest

import xmldiff as X
from fetchers.a import kxml as A
from fetchers.b import files as B
from fetchers.c import xmlread as C


def answers(data):
    return {k: X.run(f, data) for k, f in X.READERS.items()}


@pytest.mark.parametrize("name", sorted(X.FILES))
def test_hand_made_files(name):
    outs = answers(X.FILES[name])
    assert len(set(outs.values())) == 1, outs


def test_changed_files():
    rng = random.Random(11)
    seeds = [X.FILES[k] for k in X.CASES]
    for i in range(600):
        data = X.mutate(rng.choice(seeds), rng)
        outs = answers(data)
        assert len(set(outs.values())) == 1, (i, data[:120], outs)


def test_carriage_return_by_reference():
    data = X.FILES["name charref cr"]
    for out in answers(data).values():
        assert out[0] == "ok" and "\r" in out[1][0][1][0]


def _update_time(fn, data):
    try:
        v = fn(data)
    except Exception:
        return None
    return v


@pytest.mark.parametrize("text", ["1796046304", " 1796046304 ", "\n1796046304\n", "+1", "", "1 2", "0017"])
def test_update_time_text(text):
    data = ("<tables><update_time>%s</update_time></tables>" % text).encode()
    got = {_update_time(A.parse_update_time, data), _update_time(B.read_update_time, data),
           _update_time(C.read_update_time, data)}
    assert len(got) == 1, (text, got)
    if text.strip() != text:
        assert got == {None}


@pytest.mark.parametrize("inner", ["1765000000<?x y?>", "17<?x?>65", "<?x?>1765000000", "1765<a/>"])
def test_update_time_with_markup_inside_is_unusable(inner):
    data = ("<tables><update_time>%s</update_time></tables>" % inner).encode()
    got = {_update_time(A.parse_update_time, data), _update_time(B.read_update_time, data),
           _update_time(C.read_update_time, data)}
    assert got == {None}, (inner, got)
