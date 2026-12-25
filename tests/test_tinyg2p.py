"""The Python package: the tables of tests/ through the binding, on every platform that has a wheel, and what the binding
adds: types, copies, threads, fork, character offsets and lone surrogates. The reader itself is tested in Rust, apart from
random text and the last three tests, which need a small Korean model."""

import concurrent.futures, copy, functools, gzip, json, os, pickle, random, re
import pytest
from tinyg2p import G2P, Word
from tinyg2p._core import MAX_K, Core

HERE = os.path.dirname(__file__)
MODELS = os.path.join(HERE, "..", "tinyg2p", "models")
LANGS = sorted(f.removesuffix(".model.gz") for f in os.listdir(MODELS))
reader = functools.cache(G2P)
POOL = [chr(c) for c in range(32, 0x250)] + list("\n\t\r ­’ʼ‘«“") + ["\r\n", "𝐀", "😀", "\U000e0100"]


def rows(name, lang):
    # <U+XXXX> is the character of that code point, and \n and \r are line breaks.
    with open(os.path.join(HERE, name), encoding="utf-8") as fh:
        text = re.sub(r"<U\+([0-9A-Fa-f]+)>", lambda m: chr(int(m[1], 16)), fh.read())
    split = [r.split("\t") for r in text.split("\n") if r and not r.startswith("#")]
    return [[c.replace("\\r", "\r").replace("\\n", "\n") for c in r[1:]] for r in split if r[0] == lang]


@pytest.mark.parametrize("lang", LANGS)
def test_tables(lang):
    g, wrong = reader(lang), []
    wrong += [(text, got, want) for text, want in rows("cases.tsv", lang) if (got := g.ipa(text)) != want]
    for text, want, *spans in rows("runs_cases.tsv", lang):
        got = g.ipa(text), " ".join(f"{w.start}-{w.end}" for w in g.read(text))
        if got != (want, "".join(spans)):
            wrong.append((text, got, want, spans))
    for text, spans in rows("spans.tsv", lang):
        if (got := " ".join(f"{w.start}-{w.end}" for w in g.read(text))) != spans:
            wrong.append((text, got, spans))
    for text, k, want in rows("read_cases.tsv", lang):
        w = g.read(text, int(k))[0]
        if (got := " ".join([w.ipa, *(a.ipa for a in w.alternatives)])) != want:
            wrong.append((text, got, want))
    assert not wrong


def test_spans():
    # Offsets count characters, also after one of four bytes, and each alternative has the span of its word.
    words = reader("en-US").read("😀 the 😀 read", 3)
    assert [(w.start, w.end) for w in words] == [(2, 5), (8, 12)]
    assert [(a.start, a.end, a.alternatives) for a in words[1].alternatives] == [(8, 12, ())]
    assert words[1].phones == ("ˈ", "ɹ", "ɛ", "d") and 0 < words[1].p < 1


def test_wrong_types():
    g = reader("de-DE")
    for text in None, 5, b"Haus", ["Haus"]:
        for f in g.ipa, g.read:
            with pytest.raises(TypeError):
                f(text)
    for k in "3", None:
        with pytest.raises(TypeError):
            g.read("Haus", k)
    for lang in "", "../x", "\0":
        with pytest.raises(ValueError):
            G2P(lang)
    assert (g.ipa(""), g.read(""), g.ipa(" \n"), g.read(" \n")) == ("", [], " \n", [])


def test_copies_and_threads_read_alike():
    text = "我用iPhone上网，also with English words。"
    g = G2P("zh-CN")
    want = g.ipa(text), g.read(text, 3)
    for c in copy.copy(g), copy.deepcopy(g), pickle.loads(pickle.dumps(g)):
        assert (c.ipa(text), c.read(text, 3)) == want
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        assert set(pool.map(g.ipa, [text] * 200)) == {want[0]}
    word = want[1][0]
    assert pickle.loads(pickle.dumps(word)) == word
    with pytest.raises(AttributeError):
        word.ipa = "x"


def test_read_k_out_of_range():
    # A k beyond MAX_K raises, also one beyond 64 bits or every float, instead of allocating its tables.
    for k in 0, -1, 1.5, float("nan"), float("inf"), MAX_K + 1, 10**9, 2**70, 10**400, -10**400:
        with pytest.raises(ValueError, match=f"^k must be an integer from 1 to {MAX_K}$"):
            reader("de-DE").read("Haus", k)
    assert reader("de-DE").read("Haus", MAX_K)


@pytest.mark.skipif(not hasattr(os, "fork"), reason="no fork")
def test_fork():
    # The parent has threads and a full cache at the fork.
    g, texts = G2P("fr-FR"), [text for text, _ in rows("cases.tsv", "fr-FR")]
    g.ipa("\n".join(texts[:100]))
    text = "\n".join(texts[100:])
    r, w = os.pipe()
    if (pid := os.fork()) == 0:
        try:
            os.write(w, g.ipa(text).encode())
        finally:
            os._exit(0)
    os.close(w)
    with os.fdopen(r, "rb") as fh:
        got = fh.read().decode()
    os.waitpid(pid, 0)
    assert got == g.ipa(text)


@pytest.mark.parametrize("lang", ["tlh", "en", "en-us", "en_US"])
def test_unknown_language(lang):
    with pytest.raises(ValueError, match=", ".join(LANGS) + "$"):
        G2P(lang)


@functools.cache
def gap(lang):
    # What ipa writes between two words that touch: a space in a run model (zh-CN, yue-HK, ja-JP), else nothing.
    head = gzip.open(os.path.join(MODELS, f"{lang}.model.gz")).read().partition(b"\0")[0]
    return " " if "runs" in json.loads(head) else ""


def rebuild(s, words, between=""):
    # The text between two words stays as written, between that touch the gap. The words of a sign right after a letter
    # (HK$5) stand apart in every model.
    out, at = [], 0
    for i, w in enumerate(words):
        assert at <= w.start < w.end <= len(s) and "".join(w.phones) == w.ipa
        assert all(p == "ˈ" or "ˈ" not in p for p in w.phones)
        mid = s[at:w.start]
        sign = " " if i and not mid and s[at - 1].isalpha() and not s[at].isalnum() else ""
        out += [between * (i > 0 and (not mid or mid[0].isalnum())) or sign, mid, between * mid[-1:].isalnum(), w.ipa]
        at = w.end
    return "".join(out) + between * (bool(words) and s[at:at + 1].isalnum()) + s[at:]


@pytest.mark.parametrize("lang", LANGS)
def test_random_text(lang):
    g, rng = G2P(lang), random.Random(0)
    # Korean spells & together with its letters (R&D), so no space parts it from the word before.
    pool = [c for c in POOL if c != "&" or lang != "ko-KR"]
    for _ in range(2000):
        s = "".join(rng.choice(pool) for _ in range(rng.randrange(200)))
        assert g.ipa(s) == rebuild(s, g.read(s), gap(lang))
    for s in "a\ud800 the", "中国人\ud800東京\ufffd行く\udfff":
        t = s.replace("\ud800", "\ufffd").replace("\udfff", "\ufffd")
        assert g.ipa(s) == rebuild(s, g.read(s), gap(lang)) and g.read(s) == g.read(t)


JAMO = {"ᄒ": "h", "ᅡ": "a", "ᆫ": "n", "ᄀ": "k", "ᅮ": "u", "ᆨ": "k", "ᄋ": "", "ᅥ": "ʌ", "ᅢ": "ɛ", "-": ""}


def jamo(spelling={}, letters=JAMO, exceptions={"개개": "k ɛ ɡ ɛ"}, **sections):
    """A model whose alphabet is the jamo of 한국어 and 개 and the hyphen, without weights or stress, with the character
    roles of ko-KR. Its exception key 개개 is in NFC, so it holds only if the loader puts it in NFD."""
    head = gzip.open(os.path.join(MODELS, "ko-KR.model.gz")).read().partition(b"\0")[0]
    roles = json.loads(head)["classes"]["roles"]
    spelling = {"vowel_letters": ["ᅡ", "ᅮ", "ᅥ", "ᅢ"], "hiatus": [], "onset_letters": [""], "closing_letters": [], "lengthening_letters": [],
                "final_consonant_open": False, "stress_final_consonant_open": False, "classes": {}, "stress": "none", "vowel_phones": ["a", "u", "ʌ", "ɛ"],
                "form": "nfd", "apostrophe": True} | spelling
    table = "\n".join([f"0{k}" for k in exceptions] + list(exceptions.values())).encode()
    m = {"spelling": spelling, "stress_onsets": [], "crf": {"letters": {c: [p] for c, p in letters.items()}, "rows": [0, 0], "transitions": [0, 0], "stress": [0, 0]},
         "exceptions": [0, len(table)], "classes": {"roles": roles}} | sections
    return Core(json.dumps(m, ensure_ascii=False).encode() + b"\0" + table)


def words(core, s):
    return [(w.start, w.end, w.ipa) for w in core.read(s, Word)]


def test_glued():
    # An alphabet without case is cut where its letters meet numerals or foreign letters: 개개 holds after 2022. With a
    # numbers section the numeral and its counter are one word, and the spell section spells LG and A.
    read = functools.partial(words, jamo())
    assert read("3개") == [(1, 2, "kɛ")]
    assert read("2022개개 LG한국어 한국어19개, 3개-한국어") == [(4, 6, "kɛɡɛ"), (9, 12, "hankukʌ"), (13, 16, "hankukʌ"), (18, 19, "kɛ"), (22, 23, "kɛ"), (24, 27, "hankukʌ")]
    assert [(w.start, w.end) for w in reader("ko-KR").read("2022년 3개 LG전자 A씨는 Seoul에서")] == [(0, 5), (6, 8), (9, 13), (14, 17), (18, 25)]
    # The cut depends on the letter at the meeting: a cased x in the alphabet changes nothing for 개. A letter of the
    # alphabet is never foreign, also when its script is Common (ー).
    letters = {"ᄀ": "k", "ᅢ": "ɛ", "x": "ks", "ー": ""}
    read = functools.partial(words, jamo(letters=letters, exceptions={}))
    assert read("2022개 x2022개 개ー개") == [(4, 5, "kɛ"), (11, 12, "kɛ"), (13, 16, "kɛkɛ")]
    # In a cased alphabet the numbers section reads a numeral with the letters glued to it: an ending of the numeral
    # (2022er) or a code (CO2, F-16).
    assert reader("de-DE").ipa("2022er CO2 iPhone15 F-16") == "ˈtsvaɪtaʊzənttsvaɪʊnttsvantsɪɡɐ tseːˈoː ˈtsvaɪ ˈaɪfɔʊn ˈfʏnftseːn ˈɛfzɛçtseːn"


def test_nfd_keys():
    # The words of a model file in NFC hold in an NFD model: a clitic, a form table and a phrase.
    context = {"sets": {}, "initial": {}, "liaison": {}, "tables": {"form": {"한": "h a m"}}, "rules": [], "phrases": ["한 개"]}
    core = jamo(clitics={"-한": "ʌ"}, context=context)
    assert core.ipa("개-한 개-국") == "kɛʌ kɛkuk"
    assert core.ipa("한 개 한 한") == "ham kɛ han han"
    # A letter key cannot change its form, so it must be in the model's form.
    with pytest.raises(ValueError, match="normalization form"):
        jamo(transliteration={"한": "ᄀ"})


def test_pair_rule():
    # A pair map rewrites the last phone of the target and the first phone of the next word together: k h is one
    # aspirate, and n before ʌ adds an n.
    rules = [{"target": ["K"], "next": ["H"], "then": "aspirate"}, {"target": ["N"], "next": ["A"], "then": "insert"}]
    def context(**edit):
        return {"sets": {}, "phones": {"K": ["k"], "N": ["n"], "H": ["h"], "A": ["ʌ"]}, "initial": {}, "liaison": {}, "tables": {},
                "pairs": {"aspirate": {"k h": ["", "kʰ"]}, "insert": {"n ʌ": ["n", "n ʌ"]}}, "rules": rules, "phrases": []} | edit
    core = jamo(context=context(), exceptions={"개개": "k"})
    assert core.ipa("국 한 어") == "ku kʰan nʌ"
    assert words(core, "국 한") == [(0, 1, "ku"), (2, 3, "kʰan")]
    # A comma ends the chain, and a target keeps its only phone.
    assert core.ipa("국, 한 개개 한") == "kuk, han k han"
    for bad in ({"pairs": {"aspirate": {"k": ["", "kʰ"]}}}, {"pairs": {"aspirate": {"k h ʌ": ["", "kʰ"]}}}, {"pairs": {"aspirate": {" k": ["", "kʰ"]}}},
                {"pairs": {"aspirate": {"k h": ["ŋ", ""]}}}):
        with pytest.raises(ValueError):
            jamo(context=context(**bad))
