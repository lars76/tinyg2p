# /// script
# requires-python = "==3.12.*"
# dependencies = []
# ///
"""KoG2P (GPL-3.0), its g2p.py and rulebook.txt downloaded next to this file on first use, at a fixed commit. It reads
each word alone and gives two-letter phone codes (k0 aa ng), written as IPA by CODES."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import hashlib, sys, urllib.request
from pathlib import Path

NAME = "KoG2P"
TAGS = ("ko-KR",)
HERE = Path(__file__).with_name("kog2p")
FILES = {"g2p.py": "5e4a4e06974133e7f10cdb1053e5c26576357b3018167c5214095b2d7cd712d3",
         "rulebook.txt": "5e0a182b8d777fed7b7f5607f38dac691d46b24f3f88bb4609d4eeac584f937f"}
HERE.mkdir(exist_ok=True)
for name, digest in FILES.items():
    if not (HERE / name).exists():
        urllib.request.urlretrieve(f"https://raw.githubusercontent.com/scarletcho/KoG2P/cbc69bbe1439862364d4ffd1552f59b930f655c7/{name}", HERE / name)
    if hashlib.sha256((HERE / name).read_bytes()).hexdigest() != digest:
        sys.exit(f"{HERE / name}: checksum mismatch")
argv, sys.argv = sys.argv, sys.argv[:1]
sys.path.insert(0, str(HERE))
import g2p

sys.argv = argv
g2p.verbose = False
RULES = g2p.readRules(3, str(HERE / "rulebook.txt"))
CODES = {"k0": "k", "kk": "k͈", "nn": "n", "t0": "t", "tt": "t͈", "rr": "l", "mm": "m", "p0": "p", "pp": "p͈", "s0": "s",
         "ss": "s͈", "c0": "tɕ", "cc": "t͈ɕ", "ch": "tɕʰ", "kh": "kʰ", "th": "tʰ", "ph": "pʰ", "h0": "h", "kf": "k",
         "nf": "n", "tf": "t", "ll": "l", "mf": "m", "pf": "p", "ng": "ŋ", "aa": "a", "qq": "ɛ", "ya": "ja", "yq": "jɛ",
         "vv": "ʌ", "ee": "e", "yv": "jʌ", "ye": "je", "oo": "o", "wa": "wa", "wq": "wɛ", "wo": "we", "yo": "jo", "uu": "u",
         "wv": "wʌ", "we": "we", "wi": "wi", "yu": "ju", "xx": "ɯ", "xi": "ɰi", "ii": "i"}


def read_words(words, tag):
    return ["".join(CODES.get(c, c) for c in str(g2p.graph2prono(w, *RULES)).split()) for w in words]
