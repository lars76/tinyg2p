# /// script
# requires-python = ">=3.13"
# dependencies = ["g2pM==0.1.2.5", "numpy==2.5.5"]
# ///
"""g2pM: one numbered pinyin syllable per character, without tone sandhi, written as IPA by run.syllables."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

from g2pM import G2pM
from run import syllables

NAME = "g2pM"
TAGS = ("zh-CN",)
g2p = G2pM()


def read_sentence(text, tag):
    return " ".join(syllables(p, tag) for p in g2p(text, tone=True, char_split=True))
