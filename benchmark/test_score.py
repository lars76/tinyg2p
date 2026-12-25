"""Tests of score.py and run.py, and that the accuracy table of the README is the one of the shipped models. Run from the
repository, with tinyg2p installed."""

import functools
from pathlib import Path
import pytest
import run, score
from tinyg2p import G2P

reader = functools.cache(G2P)


def test_readme():
    # Scored as run.py scores every system.
    cells = []
    for t in run.TAGS:
        groups = score.bench(t)
        out = [reader(t).ipa(s) for s, _ in groups]
        iso = [reader(t).ipa(w) for _, rows in groups for _, _, w, _ in rows]
        cells.append(run.errors(t, out, iso))
    # The table of tinyg2p alone bolds every cell, the README only the best per language: compare without bold.
    row = run.table({"tinyg2p": cells}, min).splitlines()[-1].replace("**", "")
    text = (Path(__file__).parents[1] / "README.md").read_text(encoding="utf-8")
    assert row in text.replace("**", "")
    # In each language column of the README table the bold cells are those with the fewest errors.
    table = text[text.index("## Accuracy"):text.index("## Speed")].splitlines()
    rows = [[c.strip() for c in r.strip("|").split("|")[1:]] for r in table if r.startswith("| ")]
    for column in zip(*rows[1:]):
        got = [(float(c.replace("*", "")), c.startswith("**")) for c in column if c]
        assert all(bold == (x == min(got)[0]) for x, bold in got)


@pytest.mark.parametrize("gold, reading, right", [
    ("ˈpɒt", "ˈpɑːt", False),  # LOT and PALM stay apart
    ("ˈbʌtə", "ˈbətə", False),  # a stressed ʌ is not ə
    ("fəɹ", "fə", False),  # the linking r of the gold is required
    ("ˈkɑː", "ˈkɑɹ", False),  # no r before a consonant or a pause
    ("ʌnˈhæpi", "ənˈhæpi", True),  # an unstressed ʌ counts as ə
    ("ˈskwɛə", "ˈskweə", True),
    ("ˈdɹɛs", "ˈdres", True),
    ("ˈbɜːd", "ˈbəːd", True),
])
def test_judge_en_gb(gold, reading, right):
    assert score.judge(reading, gold, "en-GB") == (right, right)


def test_score_en_gb_rules():
    # The tag en-GB takes its own rules: under those of en, ɑ for ɒ would count as right.
    gold = [g for _, rows in score.bench("en-GB") for *_, g in rows]
    assert score.score("en-GB", gold)[1] == 0
    assert score.score("en-GB", [g.replace("ɒ", "ɑ") for g in gold])[2] > 0


def test_score_split():
    # A sentence output is cut at HTML tags, & and ‘ ’ as well, so the words around them align.
    assert [t for t in score.SPLIT.split(score.TAG.sub(" ", "“<i>ʒitɑ̃ kɔlɛkt&ɡo ‘p͈otɕa’ko <a href=x>")) if t] == ["ʒitɑ̃", "kɔlɛkt", "ɡo", "p͈otɕa", "ko"]


def test_ipa_tables():
    # The systems that give pinyin, Jyutping or kana are written with the tables of the models.
    assert run.syllables("bei3 jing1 2024", "zh-CN") == "pei˨˩˦tɕiŋ˥2024"
    assert run.syllables("jyut6 ping3", "yue-HK") == "jyt˨pʰiŋ˧"
    assert run.kana(["トー", "キョー"], "ja-JP") == ["toː", "kjoː"]


def test_score_glued_number():
    # A word takes the reading of the word alone only if a number is glued to it. 회고전 keeps its reading of the sentence.
    rows = [r for _, rs in score.bench("ko-KR") for r in rs]
    gold = [g for *_, g in rows]
    assert score.score("ko-KR", gold, ["x" if w == "회고전" else g for _, _, w, g in rows])[1] == 0


@pytest.mark.parametrize("reading, gold, right", [("bɛnɛt", "benɛt", True), ("bɛnɛ", "benɛt", False), ("ʒuez", "ʒue", True), ("ʒuɛ", "ʒue", False)])
def test_judge_fr_end(reading, gold, right):
    # A French reading is right with or without a final liaison consonant or ə.
    assert score.judge(reading, gold, "fr") == (right, right)
