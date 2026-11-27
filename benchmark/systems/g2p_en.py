# /// script
# requires-python = "==3.12.*"
# dependencies = ["g2p-en==2.1.0"]
# ///
"""g2p_en, its ARPAbet written as IPA. It downloads its NLTK data on first use."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import re
from g2p_en import G2p

NAME = "g2p_en"
TAGS = ("en-US",)
ARPABET = dict(AA="ɑ", AE="æ", AH="ə", AO="ɔ", AW="aʊ", AY="aɪ", EH="ɛ", ER="əɹ", EY="eɪ", IH="ɪ", IY="i", OW="oʊ", OY="ɔɪ", UH="ʊ",
               UW="u", CH="tʃ", DH="ð", HH="h", JH="dʒ", NG="ŋ", R="ɹ", SH="ʃ", TH="θ", Y="j", ZH="ʒ")
g2p = G2p()


def read_sentence(text, tag):
    ms = [re.fullmatch(r"([A-Z]+)([012]?)", p) for p in g2p(text)]
    return "".join({"1": "ˈ", "2": "ˌ"}.get(m[2], "") + ARPABET.get(m[1], m[1].lower()) if m else " " for m in ms)
