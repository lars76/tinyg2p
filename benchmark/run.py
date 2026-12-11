"""Run the systems of systems/ on the bench, one after the other, and print the accuracy and speed tables.

    python benchmark/run.py [name ...]

Each system runs in its own environment with uv run --script systems/<name>.py and prints its readings and speed as
one line of JSON. A system reads each bench sentence (read_sentence) or each bench word (read_words). A system that
reads sentences also reads each word alone, for the words that the alignment cannot match. Speed is bench words per
second, the median of up to 7 rounds (fewer once they pass 60 s), each on one thread with a fresh model loaded.

To add a system, copy a script in systems/ and change its header (dependencies and Python version), NAME, TAGS, and
read_sentence(text, tag) or read_words(words, tag). Keep the block that calls run.serve. Lock it with
uv lock --script systems/<name>.py, run it, and copy its rows into the README tables.
"""

import importlib.util, json, os, statistics, subprocess, sys, time, unicodedata
from pathlib import Path
from score import ST, bench, score

SYSTEMS = Path(__file__).parent / "systems"
TAGS = "de-DE", "en-US", "en-GB", "fr-FR", "es-ES", "it-IT", "pt-BR", "ko-KR"
ONSET = "k k͈ n t t͈ l m p p͈ s s͈ - tɕ t͈ɕ tɕʰ kʰ tʰ pʰ h".split()
VOWEL = "a ɛ ja jɛ ʌ e jʌ je o wa wɛ we jo u wʌ we wi ju ɯ ɰi i".split()
CODA = "- k k k n n n t l k m l l l p l m p p t t ŋ t t k t p t".split()


def hangul(text):
    """A Hangul pronunciation spelling (학꾜) as IPA one syllable at a time (ONSET, VOWEL, CODA), other characters kept."""
    def ipa(c):
        n = ord(c) - 0xAC00
        return (ONSET[n // 588] + VOWEL[n % 588 // 28] + CODA[n % 28]).replace("-", "") if 0 <= n < 11172 else c
    return "".join(map(ipa, unicodedata.normalize("NFC", text)))


def load(name):
    spec = importlib.util.spec_from_file_location("system", SYSTEMS / f"{name}.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def read(m, tag, sents, words):
    return [m.read_sentence(s, tag) for s in sents] if hasattr(m, "read_sentence") else m.read_words(words, tag)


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
    order = sorted(acc, key=lambda n: statistics.mean(c[0] for c in acc[n] if c))
    print(table({n: acc[n] for n in order}, min) + "\n\n" + table({n: speed[n] for n in order}, max))
