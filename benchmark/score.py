"""Score the output of one system on the bench of one language.

An output holds one reading per bench word, or one line per sentence, which is aligned to the bench words by its phones.
A word without a reading of its own, or joined to a number, takes its reading from iso, the words read alone. A stretch
between bench words takes up to 8 tokens nearly free and 4 more per digit in it, so a number read out does not push its
tokens onto the next words.

Reading and gold are mapped into the bench notation where they differ only by convention (LANG, KEEP, SAME). score
returns the number of words and the words read wrong per 100, on phones plus stress and on phones only.

zh, yue and ja have no spaces. A token is first cut into syllables or morae (CUT), and one word may take several tokens
or one token several words (WIDE). Tones count. Forgiven: zh tone sandhi (sandhi), 一 and 不 in dictionary tone, 谁 as
shéi or shuí, 个 in tone 4 or neutral, ja ou and ei for oː and eː, いう as iɯ or jɯː. Still errors: the other neutral tones
of zh, and in yue the n-l merger, a dropped ng- and the length of particles.
"""

import itertools, re, unicodedata
from pathlib import Path

ST = "ˈ"
VOW = "aeiouyɑɐɒæɛəɜɪɔøœʊʏʌɤɯɨʉɵɘɞɚɝ"
CJK_PUNCT = "，。、；：！？「」『』（）《》〈〉【】・…～〜　"
PUNCT = set(" \t.,;:!?()[]{}«»\"“”„‘’'‚-–—/…*·" + CJK_PUNCT)
SPLIT = re.compile(rf"[\s·()\[\]{{}}«»\"“”„/‘’&—{CJK_PUNCT}]+")
"""Where a sentence output is cut into tokens: spaces and the marks that never belong to a reading, also when a system
glues them to the words around (tolo·tɕutʰɛk, p͈otɕa’ko of 보자’고, kɔlɛkt&ɡo of Collect&Go, the CJK punctuation)."""
GLUE = {"Pd", "Sc", "Sm", "So"}
DIGIT_EDGE = re.compile(r"(?<=\d)(?=\D)|(?<=\D)(?=\d)")
"""Where a sentence output is also cut: at hyphens and dashes and at currency, math and other symbols (Unicode
categories GLUE, but not tone letters, which are modifier symbols, Sk), and between a digit and what is not a digit. So
text a system copies from the sentence comes apart from the readings it is glued to (Häagen-Dazs™tsyn˥ of
Häagen-Dazs™專, G2-lɵy˨ of G2-類, ka˧$65 of 價$65)."""
CJK = re.compile(r"[々-〇぀-ヿ㐀-䶿一-鿿豈-﫿\U00020000-\U0003ffff]")
"""A character of a script written without spaces: kana and Han (with 々 〆 〇)."""
TONE = "˥˦˧˨˩"
WIDE = {"zh": 8, "yue": 8, "ja": 16}
"""Per language the most tokens the alignment merges into one word, and the most words one token may span (3 else)."""
CUT = {"zh": re.compile(f"(?<=[{TONE}])(?=[^{TONE}])"), "yue": re.compile(f"(?<=[{TONE}])(?=[^{TONE}])"),
       "ja": re.compile("(?<=a)(?![ːa])|(?<=i)(?![ːi])|(?<=ɯ)(?![ːɯ])|(?<=e)(?![ːei])|(?<=o)(?![ːoɯ])|(?<=[ːɴ])(?!ː)|(?<=([ptkɕsbdɡ]))(?=\\1)")}
"""Per language where a token of a sentence output is cut before the alignment: after each tone (zh, yue), after each
mora (ja: after a vowel, its length mark or ɴ, and inside a doubled consonant, but not inside a long vowel written aː,
aa, ei or oɯ, which the alignment would otherwise give half to the next word). So a unit that spans several bench words
gives each its part, and segmentation is not scored."""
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
    "zh": [("˥+", "˥"), ("˨˩(?!˦)", "˨˩˦"), ("(ʂʰ?|ʐ)ɚ", r"\1ɨ"), ("(sʰ?)ɯ", r"\1ɨ"), ("ɚ|ə[rɻɹ](?![aeiouəɤ])", "ə˞"), ("ɪ(?=[nŋ])", "i"), ("[uo]ŋ", "ʊŋ"),
           ("ɤ(?=[nŋ])", "ə"), ("ɔ", "o"), ("[yɥ]œ", "ɥɛ"), ("ɑ", "a"), ("[χh]", "x"), ("(?<!ʈ)tʂ", "ʈʂ"), ("ʨ", "tɕ"), ("ɻ", "ʐ"),
           ("ai", "aɪ"), ("ei", "eɪ"), ("a[uo]", "aʊ"), ("ou", "oʊ"), ("j(?=[iy])", ""), ("y(?=[aeɛ])", "ɥ"), ("ɥɛ(?!n)", "ɥe"),
           ("w?u(?=[aeɛoəɤ])", "w"), ("i(?=[aeɛoəuʊ])", "j"), ("jɛ(?!n)", "je"), ("ə(?![nŋ˞])", "ɤ"),
           ("([ae])ɪ", r"\1i"), ("([ao])ʊ(?!ŋ)", r"\1u")],
    "yue": [("ː", ""), ("ɪ(?=[ŋk])", "i"), ("ʊ(?=[ŋk])", "u"), (f"(?<=[{VOW}])j", "i"), (f"(?<=[{VOW}])w", "u"), ("kʰ[wʷ]", "kʷʰ"), ("kw", "kʷ"),
            ("˨˥", "˧˥"), ("˨˧", "˩˧"), ("˥˧", "˥"), ("˥˥", "˥"), ("˧˧", "˧"), ("˨˨", "˨"), ("(?<!˨)˩+(?!˧)", "˨˩")],
    "ja": [("t([ɕs])ː", r"tt\1"), ("([^aeioɯːɴ])ː", r"\1\1"), ("[wɰ]ᵝ", "w"), ("ɯᵝ|[uʉ]", "ɯ"), ("(?<!d)z", "dz"), ("(?<!d)ʑ", "dʑ"), ("tʃ|ʨ", "tɕ"), ("dʒ|ʥ", "dʑ"), ("ʃ", "ɕ"), ("(?<!d)ʒ", "dʑ"), ("f", "ɸ"),
           ("[rɽɹl]", "ɾ"), ("n(?=i)", "ɲ"), ("ɰ(?!̃)", "w"), ("h(?=[ij])", "ç"), ("ŋ(?=[aeioɯ])", "g"), ("N|ɰ̃|[mnŋɲ](?![aeioɯ])", "ɴ"), ("([aeioɯ])\\1", r"\1ː"), ("(?<=[ɕɲç])j", "")],
}
"""Per language the rewrites of canon into the bench notation. A tag with a list of its own (en-GB) takes it, any other
tag the list of its language code. The British list keeps what British English tells apart and the en list merges: ɒ
and ɑː, ʌ and ə, ɜː and əɹ, the ɔ of cloth. It drops the length mark after mapping the symbols of other systems (eə ɛː
as ɛə, əː as ɜː, oʊ as əʊ), and it keeps a final ɹ, so a gold with linking r needs it in the reading."""
KEEP = {"ko": "ʰ͈", "zh": "ʰ˞" + TONE, "yue": "ʰʷ" + TONE, "ja": "\u0327"}
"""Per language the marks that canon keeps besides ˈ ˌ ː and the nasal tilde (Korean aspiration and tenseness, the
aspiration, erhua, labialization and tone letters of Chinese, the cedilla of Japanese ç)."""
SAME = {
    "zh": {"谁": [("ʂeɪ˧˥", "ʂweɪ˧˥")], "个": [(f"(?<=[{TONE}])kɤ˥˩", "kɤ")], "一": ["˥", "˧˥", "˥˩"], "不": ["˥˩", "˧˥"]},
    "ja": {"いう": [("jɯː", "iɯ")], "言う": [("jɯː", "iɯ")], "云う": [("jɯː", "iɯ")]},
}
"""Per language the readings of a word that count as one, by a key that the word holds: a list of rewrites (a, b) of
the reading and the gold in canon form, or in zh a list of tones, the dictionary tone of the character and then its
sandhi tones (sandhi)."""


def bench(tag):
    """Per sentence the sentence and its rows (start, end, word, gold). Each word is searched after the row before.

    The sentences are from the Leipzig Corpora Collection (CC BY 4.0) and Wikipedia (CC BY-SA 4.0)."""
    groups = []
    for r in (Path(__file__).parent / f"bench_{tag}.tsv").read_text(encoding="utf-8").splitlines():
        if r.startswith("> "):
            groups.append((r[2:], []))
            continue
        w, g, _ = r.split("\t")
        s, rows = groups[-1]
        at = rows[-1][1] if rows else 0
        a = s.index(w, at) if CJK.search(w) else re.compile(rf"(?<!\w){re.escape(w)}(?!\w)").search(s, at).start()
        rows.append((a, a + len(w), w, g))
    return groups


def isv(c):
    return unicodedata.normalize("NFD", c)[0] in VOW


def light(s):
    s = unicodedata.normalize("NFD", s).replace("ɡ", "g")
    return "".join("R" if c in "rɾɹʁʀɐɜɚɝ" else c for c in s if unicodedata.category(c).startswith("L") and c not in "ˈˌːˑ")


LEV_VOW = frozenset(VOW + "ᵻ")
"""The letters a substitution among which costs 0.5 in grow."""


def grow(parts, b):
    """The edit distance of "".join(parts[:x]) and b for each x from 1 to len(parts). A substitution costs 1, or 0.5
    between two vowels, an insertion or deletion 1."""
    prev, i, out = [j * 1.0 for j in range(len(b) + 1)], 0, []
    bv = [(y, y in LEV_VOW) for y in b]
    for p in parts:
        for x in p:
            i += 1
            c, xv, cur = float(i), x in LEV_VOW, [float(i)]
            for j, (y, yv) in enumerate(bv):
                c = min(prev[j + 1] + 1, c + 1, prev[j] + (0 if x == y else 0.5 if xv and yv else 1))
                cur.append(c)
            prev = cur
        out.append(prev[-1])
    return out


def align(s, rows, toks, most=3):
    ws, pos = [], 0
    for k, (a, b, _, g) in enumerate(rows + [(len(s), len(s), "", "")]):
        if gap := [c for c in s[pos:a] if c not in PUNCT]:
            ws.append((None, "", 8 + 4 * sum(map(str.isdecimal, gap)), len(gap)))
        if k < len(rows):
            ws.append((k, light(g), 0, 0))
        pos = b
    T = [light(t) for t in toks]
    n, m = len(T), len(ws)
    INF = float("inf")
    # A lower bound of what is left to pay from a cell (i, j), from the difference of the letters left on both sides.
    rt = list(itertools.accumulate((len(t) for t in reversed(T)), initial=0))[::-1]
    rw = list(itertools.accumulate((len(w[1]) for w in reversed(ws)), initial=0))[::-1]
    free = list(itertools.accumulate((w[0] is None for w in reversed(ws)), initial=0))[::-1]
    H = [[0 if free[j] else abs(rt[i] - rw[j]) for j in range(m + 1)] for i in range(n + 1)]

    def dp(band, cap):
        """The cost table D and the moves B within band tokens of the diagonal (all if None), without the cells whose
        cost plus lower bound passes cap."""
        D = [[INF] * (m + 1) for _ in range(n + 1)]
        B = [[(0, 0, False)] * (m + 1) for _ in range(n + 1)]
        D[0][0] = 0
        for i in range(n + 1):
            for j in range(m + 1):
                d = D[i][j]
                if d + H[i][j] > cap or band is not None and abs(i * m - j * n) > band * max(m, 1):
                    continue

                def put(x, y, c, e=False):
                    if c < D[i + x][j + y] and c + H[i + x][j + y] <= cap:
                        D[i + x][j + y], B[i + x][j + y] = c, (x, y, e)

                if i < n:
                    put(1, 0, d + len(T[i]))
                if j < m and ws[j][0] is None:
                    for x in range(min(ws[j][2], n - i) + 1):
                        put(x, 1, d + 0.1 * x + 0.01 * max(0, x - ws[j][3]))
                    continue
                if j < m:
                    put(0, 1, d + len(ws[j][1]))
                # Merges of x tokens into one word, then of one token into y words. A merge whose length difference
                # alone costs too much is skipped.
                if i == n or j == m:
                    continue
                xm = min(most, n - i)
                ym = next((y for y in range(min(most, m - j)) if ws[j + y][0] is None), min(most, m - j))
                for parts, b, steps in ((T[i:i + xm], ws[j][1], [(x, 1) for x in range(1, xm + 1)]),
                                        ([w[1] for w in ws[j:j + ym]], T[i], [(1, y) for y in range(2, ym + 1)])):
                    lens = list(itertools.accumulate(len(p) for p in parts))
                    need = [(x, y) for x, y in steps if (c := d + abs(lens[x * y - 1] - len(b)) + x + y - 2) < D[i + x][j + y]
                            and c + H[i + x][j + y] <= cap]
                    if need:
                        es = grow(parts[:max(x * y for x, y in need)], b)
                        for x, y in need:
                            e = es[x * y - 1]
                            bad = e >= 2 and e > 0.5 * max(lens[x * y - 1], len(b))
                            put(x, y, d + e + x + y - 2 + (3 if bad else 0), bad)
        return D, B

    # A first pass near the diagonal gives an upper bound of the cost. The full pass leaves out every cell above it and
    # finds the same path. The margin covers the rounding of the 0.1 steps.
    D, B = dp(6, INF)
    D, B = dp(None, D[n][m] + 1e-6)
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
    if L in ("zh", "yue"):
        s = re.sub("[ɻɹzʐ][̩̍]", "ɨ", s)
        s = re.sub("([mnŋ])[̩̍]", r"\1", s)
    s = re.sub("(.)[̩̍]", r"ə\1", s)
    if L[:2] == "en":
        s = re.sub(r"(?<=\w)ʔ", "t", s)
    s = s.replace("ʔ", "")
    keep = "ˈˌː̃" + KEEP.get(L, "")
    s = "".join(c for c in s if c in keep or not (unicodedata.category(c).startswith("M") or "ʰ" <= c <= "˿"))
    s = unicodedata.normalize("NFC", "".join(c for c in s if c in keep or unicodedata.category(c).startswith(("L", "M"))))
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


def sandhi(x, g, w, nxt):
    """zh: x and g in canon form with the tone sandhi of the word w written the same way on both. nxt is the gold of the
    words right after w, or "". A character of SAME takes its dictionary tone where g has its sandhi tone. From the last
    syllable back, a ˨˩˦ before a ˨˩˦ becomes ˧˥, and so does one before a ˧˥ that stands before such a ˨˩˦."""
    def syllables(s):
        return re.findall(f"[^{TONE}]+[{TONE}]*|[{TONE}]+", s)

    def tone(p):
        return "".join(c for c in p if c in TONE)

    xs, gs, ns = syllables(x), syllables(g), [tone(p) for p in syllables(nxt)]
    if len(xs) == len(gs) == len(w):
        for k, c in enumerate(w):
            if tone(gs[k]) in SAME["zh"].get(c, [""])[1:]:
                for p in xs, gs:
                    p[k] = p[k].rstrip(TONE) + SAME["zh"][c][0]
    start = False
    for t in reversed(ns):
        start = t == "˨˩˦" or t == "˧˥" and start
    out = []
    for p in xs, gs:
        run = start
        for k in range(len(p) - 1, -1, -1):
            t = tone(p[k])
            if t == "˨˩˦" and run:
                p[k] = p[k].rstrip(TONE) + "˧˥"
            run = t == "˨˩˦" or t == "˧˥" and run
        out.append("".join(p))
    return out


def judge(x, g, L, w="", nxt=""):
    """Whether x reads like g on phones, and on phones and stress. w is the word, nxt as in sandhi."""
    g, x = canon(g, L), canon(x, L)
    for a, b in (r for key, rs in SAME.get(L, {}).items() if key in w for r in rs if isinstance(r, tuple)):
        x, g = re.sub(a, b, x), re.sub(a, b, g)
    if L == "zh":
        x, g = sandhi(x, g, w, canon(nxt, L))
    if L == "ja" and re.fullmatch(re.escape(g).replace("oː", "o[ːɯ]").replace("eː", "e[ːi]"), x):
        x = g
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


def tokens(line, cut):
    """The tokens of one sentence output: cut at TAG, SPLIT, GLUE and DIGIT_EDGE, then by cut (CUT of the language)."""
    line = "".join(" " if unicodedata.category(c) in GLUE else c for c in TAG.sub(" ", line))
    return cut.sub(" ", DIGIT_EDGE.sub(" ", " ".join(SPLIT.split(line)))).split()


def score(tag, out, iso=None):
    L, groups = tag if tag in LANG else tag.split("-")[0], bench(tag)
    if len(out) == len(groups):
        cut = CUT.get(L, re.compile("$^"))
        out = [x for (s, rows), line in zip(groups, out) for x in align(s, rows, tokens(line, cut), WIDE.get(L, 3))]
    words = []
    for s, rows in groups:
        for k, r in enumerate(rows):
            nxt, at = "", r[1]
            for a, b, _, g in rows[k + 1:]:
                if a != at:
                    break
                nxt, at = nxt + g, b
            words.append((s, *r, nxt))
    assert len(out) == len(words) and (not iso or len(iso) == len(words))
    wp = wps = 0
    for n, (s, a, b, w, g, nxt) in enumerate(words):
        x = out[n]
        # A word glued to a number is not one token of the output. Without spaces only the next characters count.
        near = s[a - 1:a] + s[b:b + 1] if CJK.search(w) else SPLIT.split(s[:a])[-1] + " " + SPLIT.split(s[b:])[0]
        if iso and (not x or re.search(r"\d", near)):
            x = iso[n]
        po, so = judge(x, g, L, w, nxt) if x else (False, False)
        # The gold of a Korean word beside a number takes one reading of the number (40개 as 사십, not 마흔). The word is
        # right if it is right in the sentence or alone.
        if L == "ko" and iso and (re.search(r"\d\s*$", s[:a]) or re.match(r"\s*\d", s[b:])):
            po, so = max((po, so), judge(iso[n], g, L, w, nxt))
        wp += not po
        wps += not so
    return len(words), 100 * wps / len(words), 100 * wp / len(words)

