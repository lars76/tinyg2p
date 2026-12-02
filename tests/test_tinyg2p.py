import functools, gzip, json, os, pickle, random, sys
import pytest
from tinyg2p import G2P, Word
from tinyg2p._core import Core

LANGS = ["de-DE", "en-US", "es-ES", "fr-FR", "it-IT", "pt-BR"]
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


@pytest.mark.parametrize("lang, text, want", [pytest.param(*r.replace("\\r", "\r").replace("\\n", "\n").split("\t"), id=f"line {i}") for i, r in enumerate(lines("cases.tsv"), 1) if r and not r.startswith("#")])
def test_case(lang, text, want):
    assert reader(lang).ipa(text) == want


@pytest.mark.parametrize("lang, word, phones", [("de-DE", "Deutsch", "ˈ d ɔʏ tʃ"), ("en-US", "church", "ˈ tʃ ə ɹ tʃ"), ("es-ES", "chico", "ˈ tʃ i k o"), ("fr-FR", "vingt", "v ɛ̃"), ("it-IT", "pizza", "ˈ p i t ts a"), ("pt-BR", "cidade", "s i ˈ d a dʒ i")])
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


def test_readme():
    out = {t: [] for t in run.TAGS}
    for t in run.TAGS:
        for s, rows in score.bench(t):
            at = {w.start: w.ipa for w in reader(t).read(s)}
            out[t] += [at.get(r[0], "") for r in rows]
    row = run.table({"tinyg2p": [run.errors(t, out[t]) for t in run.TAGS]}, min).splitlines()[-1]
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


@pytest.mark.parametrize("lang", ["tlh", "en", "en-us", "en_US"])
def test_unknown_language(lang):
    with pytest.raises(ValueError, match=", ".join(LANGS) + "$"):
        G2P(lang)


@pytest.mark.parametrize("lang, text, spans", [r.split("\t") for r in lines("spans.tsv") if r and not r.startswith("#")])
def test_spans(lang, text, spans):
    assert " ".join(f"{w.start}-{w.end}" for w in G2P(lang).read(text)) == spans


@pytest.mark.parametrize("lang, text, want", [r.split("\t") for r in lines("context_cases.tsv") if r and not r.startswith("#")])
def test_context_case(lang, text, want):
    assert reader(lang).ipa(text) == want


def es_model(*weights):
    path = os.path.join(os.path.dirname(__file__), "..", "tinyg2p", "models", "es-ES.model.json.gz")
    m = json.loads(gzip.open(path, "rt", encoding="utf-8").read())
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
