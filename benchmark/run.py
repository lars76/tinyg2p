"""Run the systems of systems/ on the bench, one after the other, and print the accuracy and speed tables.

    python benchmark/run.py [name ...]

Each system runs in its own environment with uv run --script systems/<name>.py and prints one line of JSON. It reads
each bench sentence (read_sentence) or each bench word (read_words). Speed is bench words per second on one thread, the
median of up to 7 rounds, fewer once they pass 60 s.

To add a system, copy a script in systems/, change its header, NAME, TAGS and read_sentence(text, tag) or
read_words(words, tag), and keep the block that calls run.serve. Then run uv lock --script systems/<name>.py.

Pinyin, Jyutping and kana are written as IPA with the table of our model (syllables, kana), Korean spellings by hangul,
so notation never counts as an error.
"""

import functools, gzip, importlib.util, json, os, statistics, subprocess, sys, time, unicodedata
from pathlib import Path
from score import ST, bench, score

SYSTEMS = Path(__file__).parent / "systems"
TAGS = "de-DE", "en-US", "en-GB", "fr-FR", "es-ES", "it-IT", "pt-BR", "ko-KR", "zh-CN", "yue-HK", "ja-JP"
ONSET = "k k͈ n t t͈ l m p p͈ s s͈ - tɕ t͈ɕ tɕʰ kʰ tʰ pʰ h".split()
VOWEL = "a ɛ ja jɛ ʌ e jʌ je o wa wɛ we jo u wʌ we wi ju ɯ ɰi i".split()
CODA = "- k k k n n n t l k m l l l p l m p p t t ŋ t t k t p t".split()


def hangul(text):
    """A Hangul pronunciation spelling (학꾜) as IPA one syllable at a time (ONSET, VOWEL, CODA), other characters kept."""
    def ipa(c):
        n = ord(c) - 0xAC00
        return (ONSET[n // 588] + VOWEL[n % 588 // 28] + CODA[n % 28]).replace("-", "") if 0 <= n < 11172 else c
    return "".join(map(ipa, unicodedata.normalize("NFC", text)))


def model(tag):
    """The unpacked model file of tag, as tinyg2p ships it."""
    return gzip.decompress((Path(__file__).parents[1] / "tinyg2p" / "models" / f"{tag}.model.gz").read_bytes())


@functools.cache
def ipa_table(tag):
    """The IPA table of the model of tag: its rows (key, context, items) and the characters that a key may take from the
    next unit."""
    head, _, tail = model(tag).partition(b"\0")
    m, parts, at = json.loads(head), {}, 0
    for name, n in m.get("binary", []):
        parts[name], at = tail[at:at + n], at + n
    t = m["runs"]["ipa"]
    rows = [r.split("\t") for r in parts[t["table"][1:]].decode().split("\n")]
    return [(k, c, v.split(" ") if v else []) for k, c, v in rows], t.get("cross", "")


@functools.cache
def symbols(tag):
    """Numbered pinyin or Jyutping syllables (ni3, nei5) and their IPA. A key of one digit is a tone, a key that ends in
    a digit is a syllable, any other key is a stem that takes each tone (runs.rs Symbols::new)."""
    rows = ipa_table(tag)[0]
    tones = [(k, v) for k, _, v in rows if len(k) == 1 and k.isdigit()]
    out = {}
    for k, _, v in rows:
        if len(k) == 1 and k.isdigit():
            continue
        if k[-1].isdigit():
            out[k] = "".join(v)
        else:
            out.update((k + d, "".join(v + t)) for d, t in tones)
    return out


def syllables(text, tag):
    """The IPA of numbered syllables separated by spaces (bei3 jing1), joined. ü may be v or u:, no digit is tone 5.
    What the table does not hold (2024, NBA) is kept."""
    out = []
    for s in text.split():
        k = s.lower().replace("ü", "v").replace("u:", "v")
        out.append(symbols(tag).get(k if k[-1].isdigit() else k + "5", s))
    return "".join(out)


def kana(units, tag):
    """The IPA of each katakana string of units, read as one run with the table of tag, as output.rs Table::apply does.
    A character that no key starts is kept."""
    rows, cross = ipa_table(tag)
    plain = {k: v for k, c, v in rows if not c}
    before = {(k, c[1]): v for k, c, v in rows if c[:1] == "<"}
    after = {(k, c): v for k, c, v in rows if c and c[:1] != "<"}
    longest = max(len(k) for k, _, _ in rows)
    s = "".join(units)
    owner = [k for k, u in enumerate(units) for _ in u]
    per, last, i = [[] for _ in units], None, 0
    while i < len(s):
        for n in range(min(longest, len(s) - i), 0, -1):
            if any(owner[q] != owner[i] and s[q] not in cross for q in range(i + 1, i + n)):
                continue
            key = s[i:i + n]
            items = after.get((key, s[i + n:i + n + 1]))
            if items is None and i:
                items = before.get((key, s[i - 1]))
            if items is None:
                items = plain.get(key)
            if items is not None:
                break
        else:
            per[owner[i]].append(s[i])
            last, i = None, i + 1
            continue
        for x in items:
            if not x.startswith("+"):
                per[owner[i]].append(x)
                last = owner[i]
            elif last is None:
                per[owner[i]].append(key)
            elif not per[last][-1].endswith(x[1:]):
                per[last][-1] += x[1:]
        i += len(key)
    return ["".join(p) for p in per]


def load(name):
    spec = importlib.util.spec_from_file_location("system", SYSTEMS / f"{name}.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def read(m, tag, sents, words):
    """The outputs of m for the bench of tag. Progress goes to stderr."""
    if not hasattr(m, "read_sentence"):
        return m.read_words(words, tag)
    out, step = [], max(len(sents) // 10, 1)
    for k, s in enumerate(sents, 1):
        out.append(m.read_sentence(s, tag))
        if len(sents) > 1 and k % step == 0:
            print(f"{m.NAME} {tag}: {k}/{len(sents)} sentences", file=sys.stderr, flush=True)
    return out


def serve():
    for v in "OMP_NUM_THREADS", "MKL_NUM_THREADS", "OPENBLAS_NUM_THREADS", "RAYON_NUM_THREADS":
        os.environ[v] = "1"
    name, res = Path(sys.argv[0]).stem, {}
    for tag in load(name).TAGS:
        groups, ts = bench(tag), []
        sents, words = [s for s, _ in groups], [w for _, rows in groups for _, _, w, _ in rows]
        while len(ts) < 7 and sum(ts) < 60:
            m = load(name)
            read(m, tag, ["a"], ["a"])
            t = time.perf_counter()
            out = read(m, tag, sents, words)
            ts.append(time.perf_counter() - t)
            print(f"{m.NAME} {tag}: pass {len(ts)} took {ts[-1]:.1f}s", file=sys.stderr, flush=True)
        iso = [m.read_sentence(w, tag) for w in words] if hasattr(m, "read_sentence") else None
        res[tag] = {"out": out, "iso": iso, "speed": len(words) / statistics.median(ts)}
    print(json.dumps({"name": m.NAME, "tags": res}))


def table(rows, best):
    tops = [best((r[j][0] for r in rows.values() if r[j]), default=None) for j in range(len(TAGS))]
    lines = ["| | " + " | ".join(TAGS) + " |", "|---" * (len(TAGS) + 1) + "|"]
    for name, row in rows.items():
        lines.append(f"| {name} | " + " | ".join(c and (f"**{c[1]}**" if c[0] == t else c[1]) or "" for c, t in zip(row, tops)) + " |")
    return "\n".join(lines)


def errors(tag, out, iso=None):
    _, ps, p = score(tag, out, iso)
    words = [w for x in out for w in x.split()]
    return (ps, f"{ps:.2f}") if sum(ST in w for w in words) > len(words) / 4 else (p, f"{p:.2f}")


if __name__ == "__main__":
    acc, speed = {}, {}
    for name in sys.argv[1:] or sorted(p.stem for p in SYSTEMS.glob("*.py")):
        r = json.loads(subprocess.run(["uv", "run", "--script", SYSTEMS / f"{name}.py"], stdout=subprocess.PIPE, text=True, check=True).stdout.splitlines()[-1])
        got = [r["tags"].get(t) for t in TAGS]
        acc[r["name"]] = [g and errors(t, g["out"], g["iso"]) for t, g in zip(TAGS, got)]
        speed[r["name"]] = [g and (n := round(g["speed"]), f"{n / 1000:.0f}k" if n >= 1000 else str(n)) for g in got]
    order = sorted(acc, key=lambda n: (n != "tinyg2p", statistics.mean(c[0] for c in acc[n] if c)))
    print(table({n: acc[n] for n in order}, min) + "\n\n" + table({n: speed[n] for n in order}, max))
