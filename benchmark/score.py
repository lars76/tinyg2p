"""Score the output of one system on the bench of one language.

An output holds one reading per bench word, or one line per bench sentence that is aligned to the bench words by its
phones. A word without a reading of its own, or joined to a number, takes its reading from iso, the words read alone.
Reading and gold are both mapped into the bench notation where they differ only by convention. score returns the
number of words and the words read wrong per 100, on phones plus stress and on phones only. strict is the stricter
score of tinyg2p itself, without the mapping. The tests of tinyg2p use it.
"""

import re, unicodedata
from pathlib import Path

ST = "ˈ"
VOW = "aeiouyɑɐɒæɛəɜɪɔøœʊʏʌɤɯɨʉɵɘɞɚɝ"
PUNCT = set(" \t.,;:!?()[]{}«»\"“”„‘’'‚-–—/…*·")
SPLIT = re.compile(r"[\s·()\[\]{}«»\"“”„/‘’&]+")
"""Where a sentence output is cut into tokens: spaces and the marks that never belong to a reading, also when a system
glues them to the words around (tolo·tɕutʰɛk, p͈otɕa’ko of 보자’고, kɔlɛkt&ɡo of Collect&Go)."""
TAG = re.compile(r"</?[A-Za-z][A-Za-z0-9]*(?:\s[^<>]*)?/?>")
"""An HTML tag that a system leaves in its output (<i>ʒitɑ̃ of <i>Gitan). It is cut like a space."""
LANG = {
    "de": [("ɑ(?!̃)", "a"), ("ɒ", "ɔ"), ("ɔø", "ɔʏ"), ("ɔy", "ɔʏ"), ("ɔɪ", "ɔʏ"), ("a[ie](?!ː)", "aɪ"), ("a[uo](?!ː)", "aʊ"),
           ("χ", "x"), ("([^ˈˌ" + VOW + "ː])([ˈˌ]?)\\1", r"\2\1"), ("(?<=[ptkbdgfvszʃçxʒ])([nlm])$", r"ə\1"), ("[rʀɾɹɽɻɐɜ]", "ʁ"), (f"əʁ(?![ˈˌ]?[{VOW}])", "ʁ"), ("ʁʁ", "ʁ")],
    "en": [("ɝ", "əɹ"), ("ɚ", "əɹ"), ("ɜːɹ", "əɹ"), ("ɜː", "əɹ"), ("ɜ", "ə"), ("ʌ", "ə"), ("ɐ", "ə"), ("ᵻ", "ɪ"), ("ɒ", "ɑ"),
           ("ɾ", "T"), ("ɫ", "l"), ("[rɻɽ]", "ɹ"), ("əʊ", "oʊ"), ("ː", ""), ("ɹɹ", "ɹ"), (f"([{VOW}][ˈˌ]?)əɹ", r"\1ɹ"),
           ("eɹ", "ɛɹ"), ("iɹ", "ɪɹ"), ("uɹ", "ʊɹ"), ("oɹ", "ɔɹ"), (f"æɹ(?=[ˈˌ]?[{VOW}])", "ɛɹ"), ("ɔ(?=[ˈˌ]?[fθsʃŋg])", "ɑ"), (f"(?<=[td])([nl])(?![ˈˌ]?[{VOW}])", r"ə\1"), (f"(?<![{VOW}])ɪ$", "i")],
    "en-GB": [("ɝ", "ɜːɹ"), ("ɚ", "əɹ"), ("[rɻɽɾ]", "ɹ"), ("ɹɹ", "ɹ"), ("ɫ", "l"), ("ᵻ", "ɪ"), ("[ʌɑ]ɪ", "aɪ"), ("ɑʊ", "aʊ"), ("oʊ", "əʊ"), ("aː", "ɑː"), ("a(?![ɪʊ])", "æ"),
              ("æː", "ɑː"), ("e(?!ɪ)", "ɛ"), ("ɛː", "ɛə"), ("ɔ(?![ːɪ])", "ɒ"), ("o(?![ʊɪ])ː?", "ɔː"), ("əː", "ɜː"), ("ɜ(?!ː)", "ɜː"), ("ɪː", "ɪə"), ("iː?ə", "ɪə"), ("ɵː", "ʊə"),
              ("uː?ə", "ʊə"), ("ɐ", "ə"), ("ː", ""), (f"(?<=[td])([nl])(?![ˈˌ]?[{VOW}])", r"ə\1"), (f"(?<![{VOW}])ɪ$", "i")],
    "fr": [(f"y(?=[ˈˌ]?[{VOW}])", "ɥ"), (f"u(?=[ˈˌ]?[{VOW}])", "w"), ("[rʀɾɹɽɻχ]", "ʁ"), ("ɑ(?!̃)", "a"), ("œ̃", "ɛ̃"), ("ɐ", "a"), ("ː", ""), (ST, ""), ("ˌ", "")],
    "es": [("β", "b"), ("ð", "d"), ("ɣ", "g"), ("ɛ", "e"), ("ɔ", "o"), ("ɟʝ", "ʝ"), ("ʎ", "ʝ"), ("[ʝɪ]", "j"), ("ʊ", "w"),
           ("[ŋɱ]", "n"), ("z", "s"), ("χ", "x"), ("ː", ""), ("^([ˈˌ]?)ɾ", r"\1r"), ("([nls][ˈˌ]?)ɾ", r"\1r"), ("rr", "r"),
           (f"r(?![ˈˌ]?[{VOW}jw])", "ɾ"), ("[mn](?=[ˈˌ]?[bpmf])", "n"), ("m$", "n")],
    "it": [("(t[sʃ]|d[zʒ])ː", r"\1\1"), (f"([^{VOW}ˈˌː])ː", r"\1\1"), ("ː", ""), ("ɾ", "r"), ("[ŋɱ]", "n"), ("[ɪy]", "i"), ("ʊ", "u"),
           ("([td])([szʃʒ])([ˈˌ]?)\\1\\2", r"\1\3\1\2"), ("t([ˈˌ]?)ts", r"\1ts"), ("d([ˈˌ]?)dz", r"\1dz"), ("([ʎɲʃ])([ˈˌ]?)\\1", r"\2\1")],
    "pt": [("ː", ""), ("[ɪy]", "i"), ("æ", "a"), ("ʊ", "u"), ("ə", "a"), ("ɐ(?!\u0303)", "a"), ("ɫ", "l"), (f"(\u0303)[mnŋ](?![ˈˌ]?[{VOW}])", r"\1"),
           (f"([{VOW}])[mnŋ](?![ˈˌ]?[{VOW}])", "\\1\u0303"), ("a\u0303", "ɐ\u0303"), ("\u0303[uw]\u0303?", "\u0303w"), ("\u0303[ij]\u0303?", "\u0303j"),
           ("([aeoɐ])([ij])\u0303", "\\1\u0303j"), ("([jw])\u0303", r"\1"), ("[rxhχʀɣ]", "ʁ"), (f"ɾ(?![ˈˌ]?[{VOW}jw])", "ʁ"), ("ʁʁ", "ʁ"), (f"(?<=[pbtdkgfv])ʁ(?=[ˈˌ]?[{VOW}])", "ɾ"),
           ("e[ij](?=[ˈˌ]?ɾ)", "e"), (f"e\u0303[ij](?=[ˈˌ]?[^{VOW}ˈˌ])", "e\u0303"),
           (f"l(?![ˈˌ]?[{VOW}jw])", "w"), (f"(?<![td])[zʃʒ](?![ˈˌ]?[{VOW}jw])", "s")],
    "ko": [("ː", ""), ("q", "k"), ("b", "p"), ("d", "t"), ("g", "k"), ("tʃ", "tɕ"), ("ʑ", "ɕ"), ("tɕ͈", "t͈ɕ"), ("(?<!t)(?<!t͈)[ɕʃ]", "s"),
           ("sʰ", "s"), ("[ɦçcxɣɸβʝ]", "h"), ("(tɕ|[ptk])h", r"\1ʰ"), ("[rɾɭɫʎ]", "l"), ("ɐ", "a"), ("ɨ", "ɯ"), ("ɲ", "n"), ("ø", "we"), ("y", "wi"),
           ("ɥ", "w"), (f"ɯj(?![ˈˌ]?[{VOW}])", "ɰi")],
}
"""Per language the rewrites of canon into the bench notation. A tag with a list of its own (en-GB) takes it, any other
tag the list of its language code. The British list keeps what British English tells apart and the en list merges: ɒ
and ɑː, ʌ and ə, ɜː and əɹ, the ɔ of cloth. It drops the length mark after mapping the symbols of other systems (eə ɛː
as ɛə, əː as ɜː, oʊ as əʊ), and it keeps a final ɹ, so a gold with linking r needs it in the reading."""
KEEP = {"ko": "ʰ͈"}
"""Per language the marks that canon keeps besides ˈ ˌ ː and the nasal tilde (Korean aspiration and tenseness)."""


def bench(tag):
    groups = []
    for r in (Path(__file__).parent / f"bench_{tag}.tsv").read_text(encoding="utf-8").splitlines():
        if r.startswith("> "):
            groups.append((r[2:], []))
            continue
        w, g, _ = r.split("\t")
        s, rows = groups[-1]
        m = re.compile(rf"(?<!\w){re.escape(w)}(?!\w)").search(s, rows[-1][1] if rows else 0)
        rows.append((m.start(), m.end(), w, g))
    return groups


def isv(c):
    return unicodedata.normalize("NFD", c)[0] in VOW


def stressed(x):
    """x without ˈ, and the number of vowels before ˈ, or -1 without one."""
    a, m, b = x.partition(ST)
    return a + b, sum(map(isv, a)) if m else -1


def strict(tag, read):
    """The strict score of the bench of tag. A reading is right only when it equals the gold reading
    with ˈ on the same vowel.

    read(s) gives the words of sentence s in order as (text, ipa). A bench word takes the first word at or after the
    last one taken with the same text, or the same text and the dot that tinyg2p reads with an abbreviation. Returns the number of sentences, the number of words and per wrong word (kind,
    word, reading, gold), kind unread, phones or stress.
    """
    n, wrong, groups = 0, [], bench(tag)
    for s, rows in groups:
        words, at = read(s), 0
        for _, _, w, g in rows:
            j = next((k for k in range(at, len(words)) if words[k][0] in (w, w + ".")), None)
            x = "" if j is None else words[j][1]
            at = at if j is None else j + 1
            n += 1
            if (y := stressed(x)) != (h := stressed(g)):
                wrong.append(("unread" if not x else "phones" if y[0] != h[0] else "stress", w, x, g))
    return len(groups), n, wrong


def light(s):
    s = unicodedata.normalize("NFD", s).replace("ɡ", "g")
    return "".join("R" if c in "rɾɹʁʀɐɜɚɝ" else c for c in s if unicodedata.category(c).startswith("L") and c not in "ˈˌːˑ")


def lev(a, b):
    if len(a) < len(b):
        a, b = b, a
    prev = [j * 1.0 for j in range(len(b) + 1)]
    for i, x in enumerate(a, 1):
        cur = [float(i)]
        for j, y in enumerate(b, 1):
            sub = 0 if x == y else 0.5 if x in VOW + "ᵻ" and y in VOW + "ᵻ" else 1
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + sub))
        prev = cur
    return prev[-1]


def align(s, rows, toks):
    ws, pos = [], 0
    for k, (a, b, _, g) in enumerate(rows):
        if set(s[pos:a]) - PUNCT:
            ws.append((None, ""))
        ws.append((k, light(g)))
        pos = b
    if set(s[pos:]) - PUNCT:
        ws.append((None, ""))
    T = [light(t) for t in toks]
    n, m = len(T), len(ws)
    INF = float("inf")
    D = [[INF] * (m + 1) for _ in range(n + 1)]
    B = [[(0, 0, False)] * (m + 1) for _ in range(n + 1)]
    D[0][0] = 0
    for i in range(n + 1):
        for j in range(m + 1):
            d = D[i][j]
            if d == INF:
                continue

            def put(x, y, c, e=False):
                if c < D[i + x][j + y]:
                    D[i + x][j + y], B[i + x][j + y] = c, (x, y, e)

            if i < n:
                put(1, 0, d + len(T[i]))
            if j < m and ws[j][0] is None:
                for x in range(min(8, n - i) + 1):
                    put(x, 1, d + 0.1 * x)
                continue
            if j < m:
                put(0, 1, d + len(ws[j][1]))
            for x in range(1, 4):
                for y in range(1, 4):
                    if x > 1 and y > 1 or i + x > n or j + y > m or any(w[0] is None for w in ws[j:j + y]):
                        continue
                    u, v = "".join(T[i:i + x]), "".join(w[1] for w in ws[j:j + y])
                    e = lev(u, v)
                    bad = e >= 2 and e > 0.5 * max(len(u), len(v))
                    put(x, y, d + e + x + y - 2 + (3 if bad else 0), bad)
    out, i, j = [""] * len(rows), n, m
    while i or j:
        x, y, bad = B[i][j]
        i, j = i - x, j - y
        k = ws[j][0] if y == 1 else None
        if x and not bad and k is not None:
            out[k] = " ".join(toks[i:i + x])
    return out


def canon(s, L):
    s = unicodedata.normalize("NFD", s)
    s = re.sub(r"\([a-z-]+\)", "", s)
    s = s.replace("ɡ", "g").replace("͡", "").replace("͜", "").replace("ʧ", "tʃ").replace("ʤ", "dʒ").replace("ʦ", "ts")
    if L == "de":
        s = re.sub(f"(?<![{VOW}])[iɪ][̯̆]", "j", s)
        s = re.sub("ə[iɪ]ː?", "aɪ", s)
        s = re.sub(f"(?<![{VOW}ˈˌ])[iɪ]ː?(?=[ˈˌ]?[aeouɛɔəœøʏyʊ])", "j", s)
    s = re.sub("(.)[̩̍]", r"ə\1", s)
    if L[:2] == "en":
        s = re.sub(r"(?<=\w)ʔ", "t", s)
    s = s.replace("ʔ", "")
    keep = "ˈˌː̃" + KEEP.get(L, "")
    s = "".join(c for c in s if c in keep or not (unicodedata.category(c).startswith("M") or "ʰ" <= c <= "˿"))
    s = unicodedata.normalize("NFC", "".join(c for c in s if c in "ˈˌː" or unicodedata.category(c).startswith(("L", "M"))))
    if L == "pt":
        s = unicodedata.normalize("NFD", s)
    for a, b in LANG[L]:
        s = re.sub(a, b, s)
    return unicodedata.normalize("NFC", s)


def one_stress(s):
    if ST not in s:
        s = s.replace("ˌ", ST, 1)
    a, m, b = s.replace("ˌ", "").partition(ST)
    return a + m + b.replace(ST, "")


def stress_pos(s, L):
    a, m, b = s.partition(ST)
    if not m:
        return -1
    if L in ("es", "it", "pt"):
        f = "".join("v" if isv(c) or c in "jw" else "c" for c in a)
        n = len(re.findall("v+", f))
        return n - 1 if f.endswith("v") and b[:1] and (isv(b[0]) or b[0] in "jw") else n
    return sum(map(isv, a))


def all_primary(s, L):
    if ST not in s:
        s = s.replace("ˌ", ST, 1)
    s = s.replace("ˌ", "")
    return {stress_pos(s[:i].replace(ST, "") + s[i:], L) for i, c in enumerate(s) if c == ST}


def by_vowel(p, fn):
    out, n = [], -1
    for c in p:
        n += isv(c)
        out.append(fn(c, n, out))
    return "".join(out)


def loose(p, L, k):
    if L == "de":
        return by_vowel(p, lambda c, n, o: "" if c == "ː" and n != max(k, 0) else c)
    if L[:2] == "en":
        # Unstressed ɪ, i and ʌ count as ə. canon has made every en-US ʌ a ə already.
        return by_vowel(p, lambda c, n, o: "ə" if c in "ɪiʌ" and n != k and not (o and isv(o[-1])) else c)
    if L == "fr":
        last = sum(map(isv, p)) - 1
        m = {"ɔ": "o", "ɛ": "e", "œ": "ø"}
        return by_vowel(p, lambda c, n, o: m.get(c, c) if n < last and c in m else c)
    return p.replace("j", "i").replace("w", "u")


def skeleton(p):
    return "".join(c for c in p if not isv(c) and c not in "ːjw̃")


def close(s):
    a, m, b = s.partition(ST)
    if not m:
        return s
    n = re.match(f"[^{VOW}]*[{VOW}]+", b)
    shut = str.maketrans("ɛɔ", "eo")
    return a.translate(shut) + m + (b[:n.end()] + b[n.end():].translate(shut) if n else b)


def judge(x, g, L):
    g, x = canon(g, L), canon(x, L)
    if L == "it":
        g, x = close(g), close(x) if ST in x else x
    # A French reading may end in a liaison consonant or an ə the gold leaves out. It is right with or without them.
    if L == "fr" and x != g and (stripped := re.sub("[ztnp]?ə?$", "", x)) != x:
        return max(mark(x, g, L), mark(stripped, g, L))
    return mark(x, g, L)


def mark(x, g, L):
    """judge for x and g in canon form."""
    xs = all_primary(x, L)
    g = one_stress(g)
    gk = stress_pos(g, L)
    xk = gk if gk in xs else min(xs, default=-1)
    gp, xp = g.replace(ST, ""), re.sub("[ˈˌ]", "", x)
    if L == "it" and xk == -1:
        gv = sum(map(isv, g.partition(ST)[0])) if ST in g else -1
        xp = by_vowel(xp, lambda c, n, o: {"ɛ": "e", "ɔ": "o"}.get(c, c) if n != gv else c)
    if gk == -1 and L[:2] in ("de", "en"):
        po = skeleton(xp) == skeleton(gp)
    else:
        po = re.fullmatch("".join("[td]" if c == "T" else re.escape(c) for c in loose(xp, L, gk)), loose(gp, L, gk)) is not None
    if gk == -1:
        so = True
    elif xk == -1:
        so = re.fullmatch("c*v+c*", "".join("v" if isv(c) else "c" for c in gp if c not in "ː̃")) is not None
    else:
        so = xk == gk
    return po, po and so


def score(tag, out, iso=None):
    L, groups = tag if tag in LANG else tag[:2], bench(tag)
    if len(out) == len(groups):
        out = [x for (s, rows), line in zip(groups, out) for x in align(s, rows, [t for t in SPLIT.split(TAG.sub(" ", line)) if t])]
    words = [(s, *r) for s, rows in groups for r in rows]
    assert len(out) == len(words) and (not iso or len(iso) == len(words))
    wp = wps = 0
    for n, (s, a, b, _, g) in enumerate(words):
        x = out[n]
        # A word glued to a number, with nothing between them that SPLIT cuts at, is not one token of the output.
        if iso and (not x or re.search(r"\d", SPLIT.split(s[:a])[-1]) or re.search(r"\d", SPLIT.split(s[b:])[0])):
            x = iso[n]
        po, so = judge(x, g, L) if x else (False, False)
        wp += not po
        wps += not so
    return len(words), 100 * wps / len(words), 100 * wp / len(words)

