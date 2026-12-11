import functools, gzip, json, os, pickle, random, sys, time, unicodedata
import pytest
from tinyg2p import G2P, Word
from tinyg2p._core import MAX_K, Core

MODELS = os.path.join(os.path.dirname(__file__), "..", "tinyg2p", "models")
LANGS = sorted(f.removesuffix(".model.json.gz") for f in os.listdir(MODELS))
reader = functools.cache(G2P)
sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "benchmark"))
import run, score

POOL = [chr(c) for c in range(32, 0x250)] + list("\n\t\r ­’ʼ‘«“") + ["\r\n", "𝐀", "😀", "\U000e0100"]


def lines(name):
    with open(os.path.join(os.path.dirname(__file__), name), encoding="utf-8") as fh:
        return fh.read().splitlines()


def rebuild(s, words):
    out, at = [], 0
    for w in words:
        assert at <= w.start < w.end <= len(s) and "".join(w.phones) == w.ipa
        assert all(p == "ˈ" or "ˈ" not in p for p in w.phones)
        out += [s[at:w.start], w.ipa]
        at = w.end
    return "".join(out) + s[at:]


@pytest.mark.parametrize("lang, text, want", [pytest.param(*r.replace("\\r", "\r").replace("\\n", "\n").split("\t"), id=f"{f} line {i}") for f in ("cases.tsv", "context_cases.tsv") for i, r in enumerate(lines(f), 1) if r and not r.startswith("#")])
def test_case(lang, text, want):
    assert reader(lang).ipa(text) == want


@pytest.mark.parametrize("lang, word, phones", [("de-DE", "Deutsch", "ˈ d ɔʏ tʃ"), ("en-US", "church", "ˈ tʃ ə ɹ tʃ"), ("es-ES", "chico", "ˈ tʃ i k o"), ("fr-FR", "vingt", "v ɛ̃"), ("it-IT", "pizza", "ˈ p i t ts a"), ("pt-BR", "cidade", "s i ˈ d a dʒ i"), ("ko-KR", "국물", "k u ŋ m u l")])
def test_phones(lang, word, phones):
    assert " ".join(reader(lang).read(word)[0].phones) == phones


@pytest.mark.parametrize("lang", LANGS)
def test_bench(lang):
    g, groups = G2P(lang), score.bench(lang)
    sents = [s for s, _ in groups]
    got, read = [g.ipa(s) for s in sents], [g.read(s) for s in sents]
    assert got == [rebuild(s, words) for s, words in zip(sents, read)]
    assert got == G2P(lang).ipa("\n".join(sents)).split("\n")
    k = 2**21 // len("\n".join(sents))
    assert G2P(lang).ipa("\n".join(sents * k)) == "\n".join(got * k)
    assert pickle.loads(pickle.dumps(g)).ipa(sents[0]) == got[0]


@pytest.mark.parametrize("lang", LANGS)
def test_read_k(lang):
    g, sents = reader(lang), [s for s, _ in score.bench(lang)][:100]
    for s in sents:
        one = {k: g.read(s, k) for k in (1, 3, 5)}
        for k, words in one.items():
            assert [w[:4] for w in words] == [w[:4] for w in one[1]]
            for w, w1 in zip(words, one[1]):
                assert 0 < w.p <= 1 and w.p >= w1.p - 1e-12
                assert w.p + sum(a.p for a in w.alternatives) <= 1 + 1e-9
                assert len(w.alternatives) <= k - 1
                assert len({w.ipa, *(a.ipa for a in w.alternatives)}) == len(w.alternatives) + 1
                for a in w.alternatives:
                    assert (a.start, a.end, a.alternatives) == (w.start, w.end, ()) and "".join(a.phones) == a.ipa
                    assert 0 < a.p <= 1


@pytest.mark.parametrize("lang, text, k, want", [r.split("\t") for r in lines("read_cases.tsv") if r and not r.startswith("#")])
def test_read_case(lang, text, k, want):
    w = reader(lang).read(text, int(k))[0]
    assert " ".join([w.ipa] + [a.ipa for a in w.alternatives]) == want
    assert (w.p == 1.0) == (w.alternatives == ())


@pytest.mark.parametrize("lang, word", [("fr-FR", "amis"), ("it-IT", "pizza"), ("es-ES", "chico")])
def test_read_all(lang, word):
    # With k = MAX_K the readings of a short word the model reads hold all of its probability but a tail below 1e-6.
    w = G2P(lang).read(word, MAX_K)[0]
    assert w.p + sum(a.p for a in w.alternatives) == pytest.approx(1.0, abs=1e-6)


def test_read_p_at_most_1():
    # Adding up the paths to one reading rounds past 1 here (1.000000000000003) without the clamp in Dist::new.
    assert G2P("fr-FR").read("bon ami", MAX_K)[0].p <= 1


def test_read_k_out_of_range():
    # A k beyond MAX_K raises, also one beyond 64 bits, instead of allocating its tables.
    for k in 0, -1, 1.5, MAX_K + 1, 10**9, 2**70:
        with pytest.raises(ValueError, match=f"^k must be an integer from 1 to {MAX_K}$"):
            reader("de-DE").read("Haus", k)
    assert reader("de-DE").read("Haus", MAX_K)
    assert Word(0, 1, "a", ("a",)) == (0, 1, "a", ("a",), 1.0, ())


def test_long_tag_name():
    # A name after < longer than the 512 characters the tag check looks at, which used to panic.
    for lang in LANGS:
        assert reader(lang).ipa("<" + "a" * 600).startswith("<")


def test_ipa_after_read_is_cached():
    # read stores each word's pick where ipa looks, so ipa after read reads no word again.
    # Cached it takes about 0.3 of the cold time. The fastest of 5 runs keeps a busy machine from failing the test.
    s = " ".join(s for s, _ in score.bench("de-DE"))
    cold, warm = [], []
    for _ in range(5):
        g = G2P("de-DE")
        t = time.perf_counter()
        ipa = g.ipa(s)
        cold.append(time.perf_counter() - t)
        g = G2P("de-DE")
        g.read(s, 3)
        t = time.perf_counter()
        assert g.ipa(s) == ipa
        warm.append(time.perf_counter() - t)
    assert min(warm) < min(cold) / 2


def test_readme():
    # Scored as run.py scores every system: the sentences read whole, the words read alone. A bench tag without a
    # shipped model is an empty cell.
    cells = []
    for t in run.TAGS:
        if t not in LANGS:
            cells.append(None)
            continue
        groups = score.bench(t)
        out = [reader(t).ipa(s) for s, _ in groups]
        iso = [reader(t).ipa(w) for _, rows in groups for _, _, w, _ in rows]
        cells.append(run.errors(t, out, iso))
    row = run.table({"tinyg2p": cells}, min).splitlines()[-1]
    assert row in "\n".join(lines("../README.md"))


@pytest.mark.parametrize("lang", LANGS)
def test_random_text(lang):
    g, rng = G2P(lang), random.Random(0)
    for _ in range(2000):
        s = "".join(rng.choice(POOL) for _ in range(rng.randrange(200)))
        assert g.ipa(s) == rebuild(s, g.read(s))
    s = "a\ud800 the"
    assert g.ipa(s) == rebuild(s, g.read(s)) and g.read(s) == g.read("a\ufffd the")


@pytest.mark.skipif(not hasattr(os, "fork"), reason="no fork")
def test_fork():
    g, sents = G2P("fr-FR"), [s for s, _ in score.bench("fr-FR")]
    g.ipa(" ".join(sents[:50]))
    text = " ".join(sents[50:150])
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


@pytest.mark.parametrize("lang, text", [("fr-FR", " les «\nexperts »"), ("en-US", ' the "\nimage"')])
def test_long_text_quote(lang, text):
    assert G2P(lang).ipa("x" * 2**20 + text).endswith(G2P(lang).ipa(text))


@pytest.mark.parametrize("lang, line", [("de-DE", "Text\n- Z. B. Äpfel\n„Z. B. Äpfel\nHUNDE u. A. KATZEN\nvon J. A. D. Schmidt\n"), ("es-ES", "Hola\n¿P. ej. Madrid?\nEL 200 A.C. Y\n"), ("fr-FR", "le vent du nord,\nEst de la ville,\n"), ("es-ES", "a las 10.\nam pronto,\n"), ("fr-FR", "Fin 2023.\nEst bon,\n"), ("es-ES", "En 2023.\nAm I, a las 10 \u200eam,\n"), ("en-US", "Yes, I can\n\nWe go home now.\n"), ("en-US", "in the U.S.\nthat is it\n"), ("en-US", "We left.\n(that is it)\n"), ("en-US", 'We left.\n"that is it"\n')])
def test_long_text_chains(lang, line):
    g, s = G2P(lang), line * (2**21 // len(line))
    assert g.ipa(s) == rebuild(s, g.read(s))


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
    # A sentence output is cut at HTML tags, & and ‘ ’ as well, so the words around them align (<i>Gitan, Collect&Go,
    # 보자’고).
    assert [t for t in score.SPLIT.split(score.TAG.sub(" ", "“<i>ʒitɑ̃ kɔlɛkt&ɡo ‘p͈otɕa’ko <a href=x>")) if t] == ["ʒitɑ̃", "kɔlɛkt", "ɡo", "p͈otɕa", "ko"]


def test_score_glued_number():
    # A word takes the reading of the word alone only if a number is glued to it with nothing between them that SPLIT
    # cuts at. 회고전 before (3월27일까지) keeps its reading of the sentence.
    rows = [r for _, rs in score.bench("ko-KR") for r in rs]
    gold = [g for *_, g in rows]
    assert score.score("ko-KR", gold, ["x" if w == "회고전" else g for _, _, w, g in rows])[1] == 0


@pytest.mark.parametrize("reading, gold, right", [("bɛnɛt", "benɛt", True), ("bɛnɛ", "benɛt", False), ("ʒuez", "ʒue", True), ("ʒuɛ", "ʒue", False)])
def test_judge_fr_end(reading, gold, right):
    # A French reading is right with or without a final liaison consonant or ə, so Bennett bɛnɛt keeps the free e and
    # ɛ before the last vowel.
    assert score.judge(reading, gold, "fr") == (right, right)


@pytest.mark.parametrize("lang", ["tlh", "en", "en-us", "en_US"])
def test_unknown_language(lang):
    with pytest.raises(ValueError, match=", ".join(LANGS) + "$"):
        G2P(lang)


@pytest.mark.parametrize("lang, text, spans", [r.split("\t") for r in lines("spans.tsv") if r and not r.startswith("#")])
def test_spans(lang, text, spans):
    assert " ".join(f"{w.start}-{w.end}" for w in reader(lang).read(text)) == spans


def es_model(*weights):
    m = json.loads(gzip.open(os.path.join(MODELS, "es-ES.model.json.gz"), "rt", encoding="utf-8").read())
    m["stress_weights"] += [list(w) for w in weights]
    core = Core(json.dumps(m, ensure_ascii=False).encode())
    return lambda w: core.read(w, Word)[0].ipa


def test_group_letter():
    assert es_model()("cuida") == "ˈkwida"
    assert es_model(("GROUP_LETTER _ 0 ui", 100.0))("cuida") == "ˈkuida"
    assert es_model(("GROUP_LETTER _ 1 ui", 100.0))("cuida") == "ˈkwida"
    assert es_model(("GROUP_LETTER r_d 0 ui", 100.0))("cuida") == "ˈkwida"


def test_group_letter_key_length():
    es_model(("GROUP_LETTER abcd_efgh 0 aeiu", 1.0))
    with pytest.raises(ValueError, match="too long or unknown head"):
        es_model(("GROUP_LETTER abcd_efgh 0 aeiou", 1.0))


def jamo(spelling={}, **sections):
    """A model whose alphabet is the conjoining jamo of 한국어 and 개 and the hyphen, without weights or stress. Its
    exception key 개개 is in NFC, so it holds only if the loader puts it in NFD."""
    letters = {"ᄒ": "h", "ᅡ": "a", "ᆫ": "n", "ᄀ": "k", "ᅮ": "u", "ᆨ": "k", "ᄋ": "", "ᅥ": "ʌ", "ᅢ": "ɛ", "-": ""}
    spelling = {"vowel_letters": ["ᅡ", "ᅮ", "ᅥ", "ᅢ"], "hiatus": [], "onset_letters": [""], "closing_letters": [], "lengthening_letters": [],
                "final_consonant_open": False, "stress_final_consonant_open": False, "classes": {}, "stress": "none", "vowel_phones": ["a", "u", "ʌ", "ɛ"],
                "form": "nfd", "apostrophe": True} | spelling
    m = {"spelling": spelling, "stress_onsets": [], "letters": {c: {"labels": [p], "rows": {}} for c, p in letters.items()}, "transitions": [],
         "stress_weights": [], "exceptions": {"개개": "k ɛ ɡ ɛ"}} | sections
    return Core(json.dumps(m, ensure_ascii=False).encode())


def words(core, s):
    return [(w.start, w.end, w.ipa) for w in core.read(s, Word)]


def test_nfd_form():
    core = jamo()
    read = functools.partial(words, core)
    assert read("한국어") == [(0, 3, "hankukʌ")]
    # One word each, also before a mark, after a number (3 개 is two letters in NFD) and on a line of Latin capitals.
    assert read("한국어, 3 개 개개") == [(0, 3, "hankukʌ"), (7, 8, "kɛ"), (9, 11, "kɛɡɛ")]
    assert read("SPD UND 한국어") == [(8, 11, "hankukʌ")]
    # The shipped Korean model reads decomposed text as composed text, also across words.
    s = "내일 학교에 갈 수 있어요. 것 같다, 못 해"
    assert reader("ko-KR").ipa(unicodedata.normalize("NFD", s)) == reader("ko-KR").ipa(s)


def test_glued():
    # An alphabet without case is cut where its letters meet numerals or foreign letters, and its runs are read as
    # words: the exception 개개 holds after 2022, the numerals and Latin letters stay unread.
    read = functools.partial(words, jamo())
    assert read("3개") == [(1, 2, "kɛ")]
    assert read("2022개개 LG한국어 한국어19개, 3개-한국어") == [(4, 6, "kɛɡɛ"), (9, 12, "hankukʌ"), (13, 16, "hankukʌ"), (18, 19, "kɛ"), (22, 23, "kɛ"), (24, 27, "hankukʌ")]
    assert [(w.start, w.end) for w in reader("ko-KR").read("2022년 3개 LG전자 A씨는 Seoul에서")] == [(4, 5), (7, 8), (11, 13), (15, 17), (23, 25)]
    # The cut depends on the letter at the meeting, not on the alphabet: a cased x in it changes nothing for 개. A
    # letter of the alphabet is never foreign, also when its script is Common (ー).
    letters = {c: {"labels": [p], "rows": {}} for c, p in {"ᄀ": "k", "ᅢ": "ɛ", "x": "ks", "ー": ""}.items()}
    read = functools.partial(words, jamo(letters=letters, exceptions={}))
    assert read("2022개 x2022개 개ー개") == [(4, 5, "kɛ"), (11, 12, "kɛ"), (13, 16, "kɛkɛ")]
    # In a cased alphabet letters glued to a numeral are a code or an ending of the numeral and stay unread, only the
    # hyphen parts without a numeral are read.
    assert reader("de-DE").ipa("2022er CO2 iPhone15 F-16") == "2022er CO2 iPhone15 ˈɛf-16"


def test_nfd_keys():
    # The words of a model file in NFC hold in an NFD model: a clitic, a form table and a phrase.
    context = {"sets": {}, "initial": {}, "liaison": {}, "tables": {"form": {"한": "h a m"}}, "rules": [], "phrases": ["한 개"]}
    core = jamo(clitics={"-한": "ʌ"}, context=context)
    assert core.ipa("개-한 개-국") == "kɛʌ kɛkuk"
    assert core.ipa("한 개 한 한") == "ham kɛ han han"
    # A letter key cannot change its form, so it must be in the model's form.
    with pytest.raises(ValueError, match="normalization form"):
        jamo(transliteration={"한": "ᄀ"})


def test_unit_in_form():
    # A unit symbol after a number is tested in the model's form, so a decomposed ç is a unit like a composed one (çk
    # alone is a word).
    g = reader("es-ES")
    assert g.ipa("çk") == "esk"
    for s in ["5 çk", "de 5 é"]:
        assert [w.ipa for w in g.read(unicodedata.normalize("NFD", s))] == [w.ipa for w in g.read(s)]


def test_no_apostrophe():
    # Where the language writes no apostrophes, ‘ ’ are quotes: they neither join two runs nor stick to a word.
    text = "‘개개’개 ‘한국어 개’개 개'개"
    assert words(jamo(), text) == [(1, 5, "kɛkɛkɛ"), (7, 10, "hankukʌ"), (11, 14, "kɛɡɛ"), (15, 18, "kɛɡɛ")]
    assert words(jamo({"apostrophe": False}), text) == [(1, 3, "kɛɡɛ"), (4, 5, "kɛ"), (7, 10, "hankukʌ"), (11, 12, "kɛ"), (13, 14, "kɛ"), (15, 16, "kɛ"), (17, 18, "kɛ")]


def test_pair_chain():
    # 한 and 개 (in NFC, the model's form is NFD) rewrite the first phone of the next word by the pair map tense.
    def context(**edit):
        return {"sets": {"T": ["한", "개"]}, "initial": {}, "liaison": {}, "tables": {}, "pairs": {"tense": {"n k": ["n", "k͈"], "ɛ h": ["ɛ", "ç"]}},
                "rules": [{"target": ["T"], "then": "tense"}], "phrases": []} | edit
    core = jamo(context=context())
    assert core.ipa("한 개") == "han k͈ɛ"
    # A word with a new onset is a target too, and the next word takes its own onset after the form of its word.
    assert core.ipa("개 한 개 한국어") == "kɛ çan k͈ɛ çankukʌ"
    assert words(core, "개 한") == [(0, 1, "kɛ"), (2, 3, "çan")]
    # A comma ends the chain, and a pair outside the map changes nothing.
    assert core.ipa("한, 개 어") == "han, kɛ ʌ"
    # A map named like a table, a class phone of two phones, a class named like a set or a built-in set.
    for bad in ({"tables": {"tense": {}}}, {"phones": {"K": ["k h"]}}, {"phones": {"T": ["k"]}}, {"phones": {"STOP": ["k"]}}):
        with pytest.raises(ValueError):
            jamo(context=context(**bad))


def test_pair_after_onset():
    # A word takes the onset from the word before and then rewrites its own last phone before its next word, also an
    # exception word: 한 makes the next k tense, a final k before h is ŋ.
    rules = [{"target": ["T"], "then": "tense"}, {"target": ["K"], "next": ["H"], "then": "nasal"}]
    context = {"sets": {"T": ["한"]}, "phones": {"K": ["k"], "H": ["h"]}, "initial": {}, "liaison": {}, "tables": {},
               "pairs": {"tense": {"n k": ["n", "k͈"]}, "nasal": {"k h": ["ŋ", "h"]}}, "rules": rules, "phrases": []}
    core = jamo(context=context, exceptions={"개개": "k ɛ k"})
    assert core.ipa("국 한 국어") == "kuŋ han k͈ukʌ"
    assert core.ipa("한 국 한") == "han k͈uŋ han"
    assert words(core, "개개 한") == [(0, 2, "kɛŋ"), (3, 4, "han")]
    # A comma ends the chain, and a next word outside H changes nothing.
    assert core.ipa("국, 한 국 국 어") == "kuk, han k͈uk kuk ʌ"


def test_pair_rule():
    # A pair map rewrites the last phone of the target and the first phone of the next word together: k h is one
    # aspirate that starts the next word, and n before ʌ adds an n to it.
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


def test_pair_hyphen():
    # A pair map in a hyphen rule rewrites the last phone of the host and the first phone of its enclitic, as
    # Portuguese diz-se is ˈdʒisi with one s: n before the clitic 개 (k ɛ) is dropped. A pair outside the map changes
    # nothing.
    context = {"sets": {}, "initial": {}, "liaison": {}, "tables": {}, "pairs": {"merge": {"n k": ["", "k"]}},
               "rules": [{"gap": "hyphen", "then": "merge"}], "phrases": []}
    core = jamo(context=context, clitics={"-개": "k ɛ"})
    assert words(core, "한-개 국-개") == [(0, 3, "hakɛ"), (4, 7, "kukkɛ")]
    assert core.ipa("한-개 국-개") == "hakɛ kukkɛ"


def test_rewritten_bits():
    # The phone classes of a word follow its rewritten reading: 어 (ʌ) takes the onset k after 한 and so ends in a phone
    # of K, and a word that took the final ŋ is a prev word of N.
    rules = [{"target": ["K"], "next": ["H"], "then": "nasal"}, {"prev": ["N"], "target": ["T"], "then": "labial"},
             {"target": ["T"], "then": "tense"}]
    context = {"sets": {"T": ["한"]}, "phones": {"K": ["k"], "N": ["ŋ"], "H": ["h"]}, "initial": {}, "liaison": {}, "tables": {},
               "pairs": {"tense": {"n ʌ": ["n", "k"]}, "nasal": {"k h": ["ŋ", "h"]}, "labial": {"n ʌ": ["m", "ʌ"]}}, "rules": rules, "phrases": []}
    core = jamo(context=context)
    assert core.ipa("국 한 어") == "kuŋ ham ʌ"
    assert core.ipa("한 어 한 어") == "han ŋ ham ʌ"
